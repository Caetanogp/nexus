//! This Mac's contacts, for the Assistant's text cards (the app's `pages/agent/text_card.rs`): whether Nexus may read them, the
//! system's prompt, and the people whose name fits the one Nexus was asked to text. macOS reads them through Contacts
//! (`CNContactStore`) on this Mac; nothing is uploaded. The matching rules are `nexus_desktop_core::agent_texts`.
//!
//! Every call here blocks: the card runs it on a background thread. The prompt shows once; after that, the person
//! changes the answer in System Settings › Privacy & Security › Contacts ([`SETTINGS_URL`]). Other systems answer
//! [`Access::Unavailable`], and no card asks for them (`agent_texts::TEXTS`).

use nexus_desktop_core::agent_texts::{ContactMatch, DeviceContact, contact_matches};

/// System Settings' Contacts pane, where the person allows Nexus after a no.
pub const SETTINGS_URL: &str = "x-apple.systempreferences:com.apple.preference.security?Privacy_Contacts";

/// Whether Nexus may read this Mac's contacts.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Access {
    Granted,
    /// Not asked yet: the card explains, then asks.
    NotAsked,
    /// The person said no, or a profile forbids it.
    Denied,
    /// Not a Mac.
    #[cfg_attr(target_os = "macos", allow(dead_code))]
    Unavailable,
}

/// Whether Nexus may read the contacts now, with no prompt.
pub fn access() -> Access {
    imp::access()
}

/// The system's prompt, the first time; afterwards the answer the person gave. Blocks until they answer.
pub fn ask() -> Access {
    imp::ask()
}

/// System Settings' Contacts pane. False when it could not open.
pub fn open_settings() -> bool {
    cfg!(target_os = "macos")
        && nexus_workbench::process::command("open")
            .arg(SETTINGS_URL)
            .spawn()
            .is_ok()
}

/// The contacts whose name fits `to`, best first. Empty without access.
pub fn find(to: &str) -> Vec<ContactMatch> {
    contact_matches(&imp::read_all(), to)
}

#[cfg(target_os = "macos")]
mod imp {
    use std::ptr::NonNull;
    use std::sync::Mutex;
    use std::sync::mpsc;
    use std::time::Duration;

    use block2::RcBlock;
    use objc2::AllocAnyThread;
    use objc2::rc::Retained;
    use objc2::runtime::{Bool, ProtocolObject};
    use objc2_contacts::{
        CNAuthorizationStatus, CNContact, CNContactFamilyNameKey, CNContactFetchRequest, CNContactGivenNameKey,
        CNContactIdentifierKey, CNContactNicknameKey, CNContactPhoneNumbersKey, CNContactStore, CNEntityType,
        CNKeyDescriptor,
    };
    use objc2_foundation::{NSArray, NSError, NSString};

    use super::{Access, DeviceContact};

    fn of(status: CNAuthorizationStatus) -> Access {
        // `Limited` (macOS 15): the contacts the person shared with Nexus, which is all it may search.
        if status == CNAuthorizationStatus::Authorized || status == CNAuthorizationStatus::Limited {
            Access::Granted
        } else if status == CNAuthorizationStatus::NotDetermined {
            Access::NotAsked
        } else {
            Access::Denied
        }
    }

    pub fn access() -> Access {
        of(unsafe { CNContactStore::authorizationStatusForEntityType(CNEntityType::Contacts) })
    }

    pub fn ask() -> Access {
        let now = access();
        if now != Access::NotAsked {
            return now;
        }
        let (send, receive) = mpsc::channel::<bool>();
        let send = Mutex::new(send);
        let store = unsafe { CNContactStore::new() };
        let reply = RcBlock::new(move |granted: Bool, _error: *mut NSError| {
            if let Ok(send) = send.lock() {
                send.send(granted.as_bool()).ok();
            }
        });
        unsafe { store.requestAccessForEntityType_completionHandler(CNEntityType::Contacts, &reply) };
        // The person takes as long as they take; five minutes without an answer reads as not yet.
        match receive.recv_timeout(Duration::from_secs(300)) {
            Ok(_) => access(),
            Err(_) => Access::NotAsked,
        }
    }

    pub fn read_all() -> Vec<DeviceContact> {
        if access() != Access::Granted {
            return Vec::new();
        }
        let store = unsafe { CNContactStore::new() };
        let keys: Vec<&ProtocolObject<dyn CNKeyDescriptor>> = unsafe {
            [
                CNContactIdentifierKey,
                CNContactGivenNameKey,
                CNContactFamilyNameKey,
                CNContactNicknameKey,
                CNContactPhoneNumbersKey,
            ]
        }
        .into_iter()
        .map(ProtocolObject::from_ref)
        .collect();
        let keys = NSArray::from_slice(&keys);
        let request = unsafe { CNContactFetchRequest::initWithKeysToFetch(CNContactFetchRequest::alloc(), &keys) };
        let found: Mutex<Vec<DeviceContact>> = Mutex::new(Vec::new());
        let each = RcBlock::new(|contact: NonNull<CNContact>, _stop: NonNull<Bool>| {
            let contact = unsafe { contact.as_ref() };
            if let Ok(mut found) = found.lock() {
                found.push(read(contact));
            }
        });
        let ok = unsafe { store.enumerateContactsWithFetchRequest_error_usingBlock(&request, None, &each) };
        drop(each);
        if !ok {
            return Vec::new();
        }
        found.into_inner().unwrap_or_default()
    }

    fn read(contact: &CNContact) -> DeviceContact {
        let text = |value: Retained<NSString>| value.to_string();
        let phones = unsafe { contact.phoneNumbers() }
            .iter()
            .map(|labeled| unsafe {
                let label = labeled.label().map(text).unwrap_or_default();
                (label, labeled.value().stringValue().to_string())
            })
            .collect();
        unsafe {
            DeviceContact {
                id: text(contact.identifier()),
                given_name: text(contact.givenName()),
                family_name: text(contact.familyName()),
                nickname: text(contact.nickname()),
                phones,
            }
        }
    }
}

#[cfg(not(target_os = "macos"))]
mod imp {
    use super::{Access, DeviceContact};

    pub fn access() -> Access {
        Access::Unavailable
    }

    pub fn ask() -> Access {
        Access::Unavailable
    }

    pub fn read_all() -> Vec<DeviceContact> {
        Vec::new()
    }
}
