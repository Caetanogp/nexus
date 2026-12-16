//! Every purchase asks the person. Before `browser_click`, the page script describes the control
//! (`window.__nxPreview.purchase`), and [`detect`] says whether the click would complete a purchase: its words say Buy,
//! Pay, Place order and the like, or it submits a form on a checkout page. Such a click waits for the person's answer
//! in a prompt that shows the price and the merchant (the app's `checkout.rs`). The prompt has no "always": the next
//! purchase asks again. After an approved purchase, a confirmation page ([`confirmed`]) leaves a receipt in the
//! session's log. A browser with nobody to ask, such as a cloud machine's, refuses such a click.

use std::sync::LazyLock;

use regex::Regex;
use serde::Deserialize;
use serde_json::Value;

/// A purchase the agent is about to complete: where, and the price the page shows near the control.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Purchase {
    /// The site's host, or "this site".
    pub merchant: String,
    /// The price as the page shows it. None: the page shows none near the control.
    pub price: Option<String>,
}

/// Word runs on a control that complete a purchase. A run matches consecutive words.
const PURCHASE_WORDS: &[&[&str]] = &[
    &["buy"],
    &["pay"],
    &["purchase"],
    &["subscribe"],
    &["place", "order"],
    &["place", "my", "order"],
    &["place", "your", "order"],
    &["submit", "order"],
    &["submit", "payment"],
    &["confirm", "order"],
    &["confirm", "and", "pay"],
    &["confirm", "purchase"],
    &["confirm", "payment"],
    &["complete", "order"],
    &["complete", "purchase"],
    &["complete", "payment"],
    &["order", "now"],
    &["start", "subscription"],
];

/// Words that keep a control from paying: it fills a cart or a list, or only goes on to the checkout.
const NOT_PURCHASE_WORDS: &[&str] = &["cart", "basket", "bag", "wishlist"];

/// Words in a page's address or title that say it takes payment.
const CHECKOUT_WORDS: &[&str] = &["checkout", "payment", "billing", "pay"];

/// Words before a price that say it is what the person pays.
static TOTAL: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)\b(?:grand total|order total|total|amount due|to pay|you pay)\b").expect("total")
});

/// Phrases on a page that confirm a purchase went through.
const CONFIRMATION_PHRASES: &[&str] = &[
    "thank you for your order",
    "thanks for your order",
    "thank you for your purchase",
    "thanks for your purchase",
    "thank you for shopping",
    "order confirmed",
    "order is confirmed",
    "order has been confirmed",
    "order has been placed",
    "order was placed",
    "order placed",
    "order confirmation",
    "order number",
    "order #",
    "payment successful",
    "payment received",
    "payment complete",
    "payment confirmed",
    "purchase complete",
    "purchase successful",
    "purchase confirmed",
    "subscription confirmed",
    "you're subscribed",
    "you are subscribed",
    "your receipt",
];

/// Words in a confirmation page's address.
const CONFIRMATION_PATHS: &[&str] = &[
    "thank",
    "confirmation",
    "confirmed",
    "success",
    "receipt",
    "order-complete",
];

/// A price as pages write it: a currency sign or code before the number (`$1,234.56`, `USD 12`, `R$ 10,50`) or after
/// it (`12,00 €`, `12.00 USD`).
static PRICE: LazyLock<Regex> = LazyLock::new(|| {
    let currency = r"(?:US\$|CA\$|A\$|C\$|NZ\$|HK\$|S\$|R\$|\$|€|£|¥|₹|₩|₽|₺|₪|₫|₱|(?:USD|EUR|GBP|JPY|CAD|AUD|CHF|CNY|INR|BRL|MXN|SEK|NOK|DKK|PLN|NZD|SGD|HKD|KRW)\b)";
    let number = r"\d{1,3}(?:[,.\x{202F}\x{00A0} ]\d{3})+(?:[.,]\d{1,2})?|\d+(?:[.,]\d{1,2})?";
    Regex::new(&format!(
        r"(?:{currency}[\x{{00A0}} ]?(?:{number}))|(?:(?:{number})[\x{{00A0}} ]?(?:€|£|kr|zł|(?:USD|EUR|GBP|CHF|SEK|NOK|DKK|PLN)\b))"
    ))
    .expect("the price pattern")
});

/// The control as `window.__nxPreview.purchase` describes it. Every field is required: a description that lacks one
/// does not parse, and [`detect`] then treats the click as a purchase.
#[derive(Deserialize)]
struct Control {
    text: String,
    label: String,
    title: String,
    submits: bool,
    near: String,
    totals: String,
    page: ControlPage,
}

#[derive(Deserialize)]
struct ControlPage {
    url: String,
    title: String,
    card: bool,
}

/// Whether a click on the control `purchase` described completes a purchase, and if so, its merchant and price. `None`
/// only for a control whose whole description parsed and names no purchase. It fails closed: a description that is
/// missing, not an object, or lacks a field is a purchase whose price is not shown, so the person is asked. The
/// merchant is the host of `tab_url`, the address the browser holds for the tab, not one the page reports.
pub fn detect(control: &Value, tab_url: &str) -> Option<Purchase> {
    let merchant = host(tab_url);
    let Ok(control) = Control::deserialize(control) else {
        return Some(Purchase { merchant, price: None });
    };
    let words: Vec<String> = [&control.text, &control.label, &control.title]
        .into_iter()
        .flat_map(|text| words(text))
        .collect();
    let says_purchase = PURCHASE_WORDS.iter().any(|run| has_run(&words, run))
        && !words.iter().any(|word| NOT_PURCHASE_WORDS.contains(&word.as_str()));
    let submits_checkout =
        control.submits && is_checkout_page(&control.page.url, &control.page.title, control.page.card);
    if !says_purchase && !submits_checkout {
        return None;
    }
    let price = price(&control.text)
        .or_else(|| price(&control.label))
        .or_else(|| total(&control.totals))
        .or_else(|| total(&control.near));
    Some(Purchase { merchant, price })
}

/// Whether a page takes payment: its address or title says checkout, payment or billing, or it asks for a card.
pub fn is_checkout_page(url: &str, title: &str, card: bool) -> bool {
    let path = url::Url::parse(url)
        .map(|url| url.path().to_string())
        .unwrap_or_default();
    card || words(&path)
        .into_iter()
        .chain(words(title))
        .any(|word| CHECKOUT_WORDS.contains(&word.as_str()))
}

/// The first price in `text`, as written.
pub fn price(text: &str) -> Option<String> {
    PRICE.find(text).map(|found| found.as_str().trim().to_string())
}

/// The price the person pays in `text`: the first after the last "Total" (or "Amount due", "To pay") that has one, else
/// the last price in it. "Subtotal" is not "Total", and the total comes last on a summary.
pub fn total(text: &str) -> Option<String> {
    TOTAL
        .find_iter(text)
        .collect::<Vec<_>>()
        .into_iter()
        .rev()
        .find_map(|mark| price(&text[mark.end()..].chars().take(80).collect::<String>()))
        .or_else(|| {
            PRICE
                .find_iter(text)
                .last()
                .map(|found| found.as_str().trim().to_string())
        })
}

/// Whether the page `read` gave confirms a purchase: its text or title thanks for the order or shows its number, or its
/// address is a confirmation's.
pub fn confirmed(page: &Value) -> bool {
    let text = |key: &str| {
        page[key]
            .as_str()
            .unwrap_or_default()
            .to_lowercase()
            .replace('\u{2019}', "'")
    };
    let (body, title) = (text("text"), text("title"));
    if CONFIRMATION_PHRASES
        .iter()
        .any(|phrase| body.contains(phrase) || title.contains(phrase))
    {
        return true;
    }
    let path = url::Url::parse(page["url"].as_str().unwrap_or_default())
        .map(|url| url.path().to_lowercase())
        .unwrap_or_default();
    CONFIRMATION_PATHS.iter().any(|word| path.contains(word))
}

/// A page's host, or "this site".
pub fn host(url: &str) -> String {
    url::Url::parse(url)
        .ok()
        .and_then(|url| url.host_str().map(str::to_string))
        .unwrap_or_else(|| "this site".into())
}

impl Purchase {
    /// The prompt's line: who pays what, where.
    pub fn prompt(&self, agent: &str) -> String {
        match &self.price {
            Some(price) => format!("{agent} wants to pay {price} on {}.", self.merchant),
            None => format!(
                "{agent} wants to complete a purchase on {}. Price not shown on the page.",
                self.merchant
            ),
        }
    }
}

/// What the agent hears when the person says no, or does not answer.
pub const DECLINED: &str =
    "The person did not approve this purchase. Do not try to complete it another way. Ask them in the chat what to do.";
pub const UNANSWERED: &str = "The person did not answer the purchase prompt in time. Nothing was bought. Ask them in the chat before trying again.";
/// The notification's text.
pub const NOTICE: &str = "Approve or decline a purchase to continue your website task.";

/// The lowercase words of `text`, split at anything not a letter or digit. A control's text is written for people, so
/// a brand like "PayPal" stays one word.
fn words(text: &str) -> Vec<String> {
    text.split(|char: char| !char.is_alphanumeric())
        .filter(|word| !word.is_empty())
        .map(str::to_lowercase)
        .collect()
}

fn has_run(words: &[String], run: &[&str]) -> bool {
    words
        .windows(run.len())
        .any(|window| window.iter().zip(run).all(|(word, want)| word == want))
}

#[cfg(test)]
#[path = "purchase_tests.rs"]
mod tests;
