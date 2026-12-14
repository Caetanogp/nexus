//! A purchase the person approved in the session's browser leaves its receipt in the session's log, as a typed
//! [`WbEvent::Receipt`]: reopening the session shows it again. Nexus writes it, not the agent.

use crate::event::{Receipt, StoredEvent, WbEvent};
use crate::{Result, Workbench};

impl Workbench {
    /// Records the receipt of a purchase made in session `thread_id`. A receipt names its merchant and its page.
    pub fn record_receipt(&self, thread_id: &str, receipt: Receipt) -> Result<StoredEvent> {
        if receipt.merchant.trim().is_empty() || receipt.url.trim().is_empty() {
            return Err("A receipt names its merchant and its page.".into());
        }
        // The session must exist: an unknown id fails here, not as an orphan event.
        self.record(thread_id)?;
        self.append(thread_id, WbEvent::Receipt(receipt))
    }
}

impl Receipt {
    /// The transcript's line for it: "Receipt: $12.00 at shop.example.com".
    pub fn line(&self) -> String {
        match &self.amount {
            Some(amount) => format!("Receipt: {amount} at {}", self.merchant),
            None => format!("Receipt: purchase at {} (price not shown on the page)", self.merchant),
        }
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use crate::event::{Receipt, WbEvent};

    #[test]
    fn a_receipt_event_round_trips_as_contract_ts_reads_it() {
        let event = WbEvent::Receipt(Receipt {
            merchant: "shop.example.com".into(),
            amount: Some("$12.00".into()),
            url: "https://shop.example.com/thanks".into(),
            at: 1_000,
        });
        let wire = json!({
            "kind": "receipt", "merchant": "shop.example.com", "amount": "$12.00",
            "url": "https://shop.example.com/thanks", "at": 1_000,
        });
        assert_eq!(serde_json::to_value(&event).expect("JSON"), wire);
        assert_eq!(serde_json::from_value::<WbEvent>(wire).expect("an event"), event);
        // A page that showed no price: no amount on the wire.
        let none = json!({ "kind": "receipt", "merchant": "m.example", "url": "https://m.example/ok", "at": 1 });
        let WbEvent::Receipt(read) = serde_json::from_value::<WbEvent>(none).expect("an event") else {
            panic!("a receipt");
        };
        assert_eq!(read.amount, None);
        assert_eq!(
            read.line(),
            "Receipt: purchase at m.example (price not shown on the page)"
        );
        let WbEvent::Receipt(paid) = event else { unreachable!() };
        assert_eq!(paid.line(), "Receipt: $12.00 at shop.example.com");
    }
}
