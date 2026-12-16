//! The purchase prompt and the receipt (`purchase.rs` decides what is a purchase). Before `browser_click`, a control
//! that completes a purchase shows its tab to the person with the price and the merchant, and the click waits for
//! Approve or Decline, up to `access::WAIT`. There is no "always": each purchase asks. After an approved click, the
//! tab is watched for a confirmation page for [`RECEIPT_WATCH`]; when one shows, the browser sends its receipt
//! (`BrowserEvent::Receipt`) and the session's log keeps it.

use std::time::{Duration, Instant};

use gpui_kit::*;
use nexus_browser::access;
use serde_json::{Value, json};

use super::purchase::{self, Purchase};
use super::{Guard, INVALID, TOOK_OVER, Weak, evaluate_guarded, pause, read};
use crate::browser::{Browser, BrowserEvent};

/// How long an approved purchase's tab is watched for its confirmation page.
const RECEIPT_WATCH: Duration = Duration::from_secs(90);
/// How often the watch reads the tab.
const RECEIPT_STEP: Duration = Duration::from_secs(1);

/// A purchase on screen, waiting for the person: what, on which tab, and their answer once given.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PurchaseAsk {
    pub id: u64,
    pub purchase: Purchase,
    pub tab: String,
    pub answer: Option<bool>,
}

/// The page as the click found it, so a confirmation that was already there before does not count.
pub(super) struct Before {
    url: String,
    confirmed: bool,
}

/// Before `browser_click`: when the click completes a purchase, ask the person and wait. `Ok(None)` for any other
/// click; `Ok(Some(..))` once the person approved; an error the agent reads when they declined, did not answer or took
/// the browser.
pub(super) async fn ask(
    this: &Weak,
    cx: &mut AsyncWindowContext,
    tab: &str,
    args: &Value,
    valid: &Guard,
) -> Result<Option<(Purchase, Before)>, String> {
    let selector = args["selector"]
        .as_str()
        .filter(|value| value.len() <= 2000)
        .ok_or("A selector is required.")?;
    // The tab's address as the browser holds it: the merchant, and where the page stood before the click.
    let tab_url = read(this, cx, |browser| browser.tabs.find(tab).map(|page| page.url.clone()))?
        .ok_or("The browser tab closed.")?;
    let expression = format!("window.__nxPreview.purchase({})", json!(selector));
    // A description the page could not give (no page script, a timeout, a script error) fails closed: `detect` reads
    // `Null` as a purchase with no price shown. Only an ended credential or a closed browser stops the call here.
    let control = match evaluate_guarded(this, cx, tab, &expression, Some(valid)).await {
        Ok(control) => control,
        Err(_) if !valid() => return Err(INVALID.into()),
        Err(error) => {
            log::warn!("purchase check: the page did not describe the control, so the person is asked: {error}");
            Value::Null
        }
    };
    let Some(found) = purchase::detect(&control, &tab_url) else {
        return Ok(None);
    };
    // A page that cannot be read counts as already confirmed: then only a new address shows a receipt.
    let confirmed = match evaluate_guarded(this, cx, tab, "window.__nxPreview.read()", Some(valid)).await {
        Ok(page) => purchase::confirmed(&page),
        Err(_) if !valid() => return Err(INVALID.into()),
        Err(_) => true,
    };
    let before = Before {
        url: tab_url,
        confirmed,
    };
    let (id, session, title) = this
        .update_in(cx, |browser, window, cx| {
            if browser.purchase.is_some() {
                return Err("A purchase already waits for the person's answer. Wait for it first.".to_string());
            }
            Ok((
                browser.ask_purchase(tab, found.clone(), window, cx),
                browser.session.clone(),
                browser.title.clone(),
            ))
        })
        .map_err(|_| "The person closed the browser.".to_string())??;
    use nexus_desktop_core::notify::Notifier;
    crate::notify::GpuiNotifier.show(None, &session, &title, purchase::NOTICE);
    let deadline = Instant::now() + access::WAIT;
    let answer = loop {
        if !valid() {
            break Err(INVALID.to_string());
        }
        let state = read(this, cx, |browser| {
            let allowed = !browser.agent_paused && browser.tabs.find(tab).is_some_and(|page| page.agent_allowed);
            let ask = browser.purchase.as_ref().filter(|ask| ask.id == id);
            (allowed, ask.map(|ask| ask.answer))
        })?;
        match state {
            (_, Some(Some(true))) => break Ok(()),
            (_, Some(Some(false))) | (_, None) => break Err(purchase::DECLINED.to_string()),
            (false, _) => break Err(TOOK_OVER.to_string()),
            (true, Some(None)) => {}
        }
        if Instant::now() >= deadline {
            break Err(purchase::UNANSWERED.to_string());
        }
        pause(cx).await;
    };
    let _ = this.update(cx, |browser, cx| browser.end_purchase(id, cx));
    answer.map(|()| Some((found, before)))
}

/// After an approved click: watch tab `tab` for its confirmation page, and send its receipt when it shows.
pub(super) fn watch(this: &Weak, cx: &mut AsyncWindowContext, tab: &str, found: Purchase, before: Before) {
    let tab = tab.to_string();
    let watcher = this.clone();
    let task = cx.spawn(async move |cx| {
        let deadline = Instant::now() + RECEIPT_WATCH;
        while Instant::now() < deadline {
            cx.background_executor().timer(RECEIPT_STEP).await;
            let loading = read(&watcher, cx, |browser| {
                browser.tabs.find(&tab).map(|page| page.loading.loading)
            });
            match loading {
                Ok(Some(false)) => {}
                Ok(Some(true)) => continue,
                _ => return,
            }
            let Ok(page) = evaluate_guarded(&watcher, cx, &tab, "window.__nxPreview.read()", None).await else {
                continue;
            };
            let url = page["url"].as_str().unwrap_or_default();
            if !purchase::confirmed(&page) || (before.confirmed && url == before.url) {
                continue;
            }
            let receipt = nexus_workbench::event::Receipt {
                merchant: found.merchant.clone(),
                amount: found
                    .price
                    .clone()
                    .or_else(|| purchase::total(page["text"].as_str().unwrap_or_default())),
                url: url.to_string(),
                at: chrono::Utc::now().timestamp_millis(),
            };
            let _ = watcher.update(cx, |_, cx| cx.emit(BrowserEvent::Receipt(receipt)));
            return;
        }
    });
    let _ = this.update(cx, |browser, _| browser.receipt_watch = Some(task));
}

impl Browser {
    /// Show a purchase to the person: its tab on screen, and the prompt with its price, until they answer.
    fn ask_purchase(&mut self, tab: &str, found: Purchase, window: &mut Window, cx: &mut Context<Self>) -> u64 {
        self.purchases += 1;
        if let Some(index) = self.tabs.tabs.iter().position(|page| page.id == tab) {
            self.tabs.select(index);
            self.show_current(window, cx);
        }
        self.purchase = Some(PurchaseAsk {
            id: self.purchases,
            purchase: found,
            tab: tab.into(),
            answer: None,
        });
        cx.emit(BrowserEvent::Permission);
        cx.notify();
        self.purchases
    }

    /// The person's answer to the purchase on screen: approve this one purchase, or decline it.
    pub fn answer_purchase(&mut self, approve: bool, cx: &mut Context<Self>) {
        if let Some(ask) = self.purchase.as_mut().filter(|ask| ask.answer.is_none()) {
            ask.answer = Some(approve);
            cx.emit(BrowserEvent::Permission);
            cx.notify();
        }
    }

    /// The purchase on screen, for the conversation's prompt.
    pub fn purchase_request(&self) -> Option<&PurchaseAsk> {
        self.purchase.as_ref().filter(|ask| ask.answer.is_none())
    }

    fn end_purchase(&mut self, id: u64, cx: &mut Context<Self>) {
        if self.purchase.as_ref().is_some_and(|ask| ask.id == id) {
            self.purchase = None;
            cx.emit(BrowserEvent::Permission);
            cx.notify();
        }
    }
}

#[cfg(test)]
mod tests {
    use core::prelude::v1::test;

    use gpui_kit::*;

    use super::Purchase;
    use crate::browser::Browser;

    #[gpui_kit::test]
    fn a_purchase_shows_its_tab_and_asks_each_time(cx: &mut TestAppContext) {
        cx.update(|cx| {
            gpui_kit::init(cx);
            cx.set_global(crate::pages::Theme(crate::palette::Palette::for_choice(
                crate::palette::ThemeChoice::Dark,
                WindowAppearance::Dark,
            )));
        });
        let (browser, cx) = cx.add_window_view(|window, cx| {
            let mut browser = Browser::new(
                "purchase".into(),
                None,
                nexus_browser::profile::Profile::new("activity-test", "purchase", false),
                None,
                window,
                cx,
            );
            browser.allow_agent();
            browser
        });
        let found = Purchase {
            merchant: "shop.example.com".into(),
            price: Some("$15.12".into()),
        };
        browser.update_in(cx, |browser, window, cx| {
            browser.tabs.add("https://docs.example.com/").unwrap();
            let index = browser.tabs.add("https://shop.example.com/checkout").unwrap();
            let tab = browser.tabs.tabs[index].id.clone();
            browser.tabs.select(0);
            let first = browser.ask_purchase(&tab, found.clone(), window, cx);
            // The person sees the checkout tab and the price.
            assert_eq!(browser.tabs.current().map(|page| page.id.clone()), Some(tab.clone()));
            assert_eq!(browser.purchase_request().map(|ask| &ask.purchase), Some(&found));
            browser.answer_purchase(true, cx);
            assert!(browser.purchase_request().is_none(), "answered");
            // A second answer does not change the first.
            browser.answer_purchase(false, cx);
            assert_eq!(browser.purchase.as_ref().and_then(|ask| ask.answer), Some(true));
            browser.end_purchase(first, cx);
            assert!(browser.purchase.is_none());
            // Approving leaves no grant behind: the next purchase asks again.
            let second = browser.ask_purchase(&tab, found.clone(), window, cx);
            assert!(second > first && browser.purchase_request().is_some());
            browser.answer_purchase(false, cx);
            assert_eq!(browser.purchase.as_ref().and_then(|ask| ask.answer), Some(false));
        });
    }
}
