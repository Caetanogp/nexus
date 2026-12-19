//! Nexus: System notifications share one background D-Bus connection.

use std::cell::RefCell;
use std::rc::Rc;

use ashpd::zbus::connection::Builder;
use futures::StreamExt as _;
use futures::channel::mpsc;
use gpui::{BackgroundExecutor, ForegroundExecutor, SystemNotification, SystemNotificationResponse, Task};

mod bus;
mod live;
mod pending;

type ResponseCallback = Rc<RefCell<Option<Box<dyn FnMut(SystemNotificationResponse)>>>>;

pub(crate) struct SystemNotificationState {
    commands: mpsc::UnboundedSender<bus::Command>,
    _bus_task: Task<()>,
    response_receiver: Option<mpsc::UnboundedReceiver<SystemNotificationResponse>>,
    callback: ResponseCallback,
    _response_task: Option<Task<()>>,
}

impl SystemNotificationState {
    pub(crate) fn new(executor: &BackgroundExecutor) -> Self {
        let (response_sender, response_receiver) = mpsc::unbounded();
        let (commands, receiver) = mpsc::unbounded();
        let bus_task = executor.spawn(bus::NotificationBus::run(
            Builder::session,
            bus::CALL_TIMEOUT,
            receiver,
            response_sender,
        ));
        Self {
            commands,
            _bus_task: bus_task,
            response_receiver: Some(response_receiver),
            callback: Rc::new(RefCell::new(None)),
            _response_task: None,
        }
    }

    pub(crate) fn show(&self, app_name: Option<&str>, notification: SystemNotification) {
        let _ = self.commands.unbounded_send(bus::Command::Show {
            app_name: app_name.map(str::to_owned),
            notification,
        });
    }

    pub(crate) fn dismiss(&self, tag: &str) {
        let _ = self.commands.unbounded_send(bus::Command::Dismiss(tag.into()));
    }

    pub(crate) fn on_response(
        &mut self,
        executor: &ForegroundExecutor,
        callback: Box<dyn FnMut(SystemNotificationResponse)>,
    ) {
        *self.callback.borrow_mut() = Some(callback);

        // The background bus hands responses to the callback on the main thread.
        if let Some(mut receiver) = self.response_receiver.take() {
            let callback = self.callback.clone();
            self._response_task = Some(executor.spawn(async move {
                while let Some(response) = receiver.next().await {
                    // Take the callback out for the call: it may re-enter the
                    // platform or replace itself.
                    let taken = callback.borrow_mut().take();
                    if let Some(mut taken) = taken {
                        taken(response);
                        callback.borrow_mut().get_or_insert(taken);
                    }
                }
            }));
        }
    }
}

#[cfg(all(test, target_os = "linux"))]
#[path = "system_notifications/bus_tests.rs"] // Nexus: Run notification tests on an isolated bus.
mod bus_tests;
