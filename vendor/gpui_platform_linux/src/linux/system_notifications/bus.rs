//! Nexus: Keep one connection and consume its replies and signals in wire order.

use std::{collections::HashMap, num::NonZeroU32, time::Duration};

use ashpd::zbus::{
    Connection, MatchRule, Message, MessageStream,
    connection::Builder,
    fdo::DBusProxy,
    message::{self, Type},
    names::OwnedUniqueName,
    zvariant::Value,
};
use futures::{FutureExt as _, StreamExt as _, channel::mpsc, select_biased};
use gpui::{SharedString, SystemNotification, SystemNotificationResponse};

use super::{
    live::{DEFAULT_ACTION, Entry, Live, response_action_id},
    pending::{Pending, Signal, SignalKind},
};

pub(super) const SERVICE: &str = "org.freedesktop.Notifications";
pub(super) const PATH: &str = "/org/freedesktop/Notifications";
const DBUS: &str = "org.freedesktop.DBus";
const DBUS_PATH: &str = "/org/freedesktop/DBus";
pub(super) const CALL_TIMEOUT: Duration = Duration::from_secs(5);

pub(super) enum Command {
    Show {
        app_name: Option<String>,
        notification: SystemNotification,
    },
    Dismiss(SharedString),
}

pub(super) struct NotificationBus {
    connection: Connection,
    messages: MessageStream,
    responses: mpsc::UnboundedSender<SystemNotificationResponse>,
    live: Live,
    pending: Pending,
    call_timeout: Duration,
    owner: Owner,
}

enum Owner {
    Unknown,
    Absent,
    Present(OwnedUniqueName),
}

impl NotificationBus {
    pub(super) async fn run(
        connect: impl Fn() -> ashpd::zbus::Result<Builder<'static>>,
        call_timeout: Duration,
        mut commands: mpsc::UnboundedReceiver<Command>,
        responses: mpsc::UnboundedSender<SystemNotificationResponse>,
    ) {
        while let Some(command) = commands.next().await {
            if !matches!(command, Command::Show { .. }) {
                continue;
            }
            let mut bus = match smol::future::race(
                async { Self::connect(connect()?, call_timeout, responses.clone()).await },
                async {
                    smol::Timer::after(CALL_TIMEOUT).await;
                    Err(std::io::Error::new(std::io::ErrorKind::TimedOut, "connection timed out").into())
                },
            )
            .await
            {
                Ok(bus) => bus,
                Err(error) => {
                    log::warn!("failed to connect to the session bus for system notifications: {error}");
                    continue;
                }
            };

            if bus.handle_command(command).await.is_ok() {
                bus.serve(&mut commands).await;
            }
        }
    }

    async fn serve(&mut self, commands: &mut mpsc::UnboundedReceiver<Command>) {
        loop {
            select_biased! {
                message = self.messages.next().fuse() => match message {
                    Some(Ok(message)) => self.handle_message(&message),
                    Some(Err(error)) => {
                        log::debug!("system notification bus disconnected: {error}");
                        return;
                    }
                    None => return,
                },
                command = commands.next().fuse() => {
                    let Some(command) = command else { return };
                    if self.handle_command(command).await.is_err() {
                        return;
                    }
                },
            }
        }
    }

    async fn connect(
        builder: Builder<'static>,
        call_timeout: Duration,
        responses: mpsc::UnboundedSender<SystemNotificationResponse>,
    ) -> ashpd::zbus::Result<Self> {
        let connection = builder.build().await?;
        let messages = MessageStream::from(&connection);
        let dbus = DBusProxy::new(&connection).await?;
        for member in ["ActionInvoked", "NotificationClosed"] {
            dbus.add_match_rule(
                MatchRule::builder()
                    .msg_type(Type::Signal)
                    .sender(SERVICE)?
                    .path(PATH)?
                    .interface(SERVICE)?
                    .member(member)?
                    .build(),
            )
            .await?;
        }
        dbus.add_match_rule(
            MatchRule::builder()
                .msg_type(Type::Signal)
                .sender(DBUS)?
                .path(DBUS_PATH)?
                .interface(DBUS)?
                .member("NameOwnerChanged")?
                .arg(0, SERVICE)?
                .build(),
        )
        .await?;
        Ok(Self {
            connection,
            messages,
            responses,
            live: Live::default(),
            pending: Pending::default(),
            call_timeout,
            owner: Owner::Unknown,
        })
    }

    async fn handle_command(&mut self, command: Command) -> Result<(), ()> {
        let (method, result) = match command {
            Command::Show { app_name, notification } => ("Notify", self.show(app_name, notification).await),
            Command::Dismiss(tag) => ("CloseNotification", self.dismiss(tag).await),
        };
        match result {
            Ok(()) => Ok(()),
            Err(CallError::Failed(error)) => {
                log::warn!("system notification {method} failed: {error}");
                Ok(())
            }
            Err(CallError::ReplyTimeout) => {
                log::warn!("system notification {method} timed out waiting for the reply");
                Ok(())
            }
            Err(CallError::Disconnected) => {
                log::warn!("system notification {method} failed: the session bus disconnected");
                Err(())
            }
        }
    }

    async fn dismiss(&mut self, tag: SharedString) -> Result<(), CallError> {
        let Some((destination, id)) = self.live_destination(&tag) else {
            return Ok(());
        };
        let request = Self::method(destination, "CloseNotification")?.build(&(id,))?;
        let owner = destination.to_owned();
        self.exchange(request).await?;
        if self.live_destination(&tag) == Some((&owner, id)) {
            self.live.remove(id);
        }
        Ok(())
    }

    fn live_destination(&self, tag: &SharedString) -> Option<(&str, u32)> {
        let Owner::Present(owner) = &self.owner else {
            return None;
        };
        // An id belongs to this owner. The well-known name can move before the call arrives.
        self.live.id_for(tag).map(|id| (owner.as_str(), id))
    }

    fn method<'a>(destination: &'a str, name: &'static str) -> ashpd::zbus::Result<message::Builder<'a>> {
        Message::method_call(PATH, name)?
            .interface(SERVICE)?
            .destination(destination)
    }

    async fn show(&mut self, app_name: Option<String>, notification: SystemNotification) -> Result<(), CallError> {
        let SystemNotification {
            tag,
            title,
            body,
            actions,
        } = notification;
        let mut entry = Entry {
            tag,
            action_ids: HashMap::new(),
        };
        let mut wire_actions = vec![DEFAULT_ACTION.to_owned(), DEFAULT_ACTION.to_owned()];
        for (index, action) in actions.into_iter().enumerate() {
            let id = format!("gpui-action-{index}");
            wire_actions.push(id.clone());
            wire_actions.push(action.label.to_string());
            entry.action_ids.insert(id, action.id);
        }

        let app_name = app_name.unwrap_or_else(|| {
            std::env::current_exe()
                .ok()
                .and_then(|path| path.file_name().map(|name| name.to_string_lossy().into_owned()))
                .unwrap_or_default()
        });
        let (destination, replaces_id) = self.live_destination(&entry.tag).unwrap_or((SERVICE, 0));
        let hints = HashMap::<&str, Value<'_>>::new();
        let request = Self::method(destination, "Notify")?.build(&(
            app_name,
            replaces_id,
            "",
            title.as_ref(),
            body.as_ref(),
            wire_actions,
            hints,
            -1_i32,
        ))?;
        let serial = request.primary_header().serial_num();
        self.pending.push(serial, entry);
        match self.exchange(request).await {
            Ok(reply) => self.track_reply(serial, &reply)?,
            Err(error) => {
                if matches!(error, CallError::ReplyTimeout) {
                    self.pending.keep_late();
                } else {
                    self.pending.take(serial);
                }
                return Err(error);
            }
        }
        Ok(())
    }

    fn track_reply(&mut self, serial: NonZeroU32, reply: &Message) -> ashpd::zbus::Result<()> {
        let Some((index, entry, signals)) = self.pending.take(serial) else {
            return Ok(());
        };
        let header = reply.header();
        let Some(sender) = header.sender() else {
            return Ok(());
        };
        match &self.owner {
            Owner::Unknown => self.owner = Owner::Present(sender.to_owned().into()),
            Owner::Present(owner) if sender == &**owner => {}
            Owner::Absent | Owner::Present(_) => {
                log::debug!("ignored Notify reply after the notification server changed");
                return Ok(());
            }
        }
        let id = reply.body().deserialize()?;
        self.pending.discard_older(index, &entry);
        self.live.insert(id, entry);
        for signal in signals {
            if signal.id == id && sender == &*signal.sender {
                self.deliver_signal(signal);
            }
        }
        Ok(())
    }

    fn handle_message(&mut self, message: &Message) {
        match (message.message_type(), message.header().reply_serial()) {
            (Type::MethodReturn, Some(serial)) => {
                if let Err(error) = self.track_reply(serial, message) {
                    log::warn!("system notification late Notify reply failed: {error}");
                }
            }
            (Type::Error, Some(serial)) => {
                self.pending.take(serial);
            }
            (Type::Signal, _) => self.handle_signal(message),
            _ => {}
        }
    }

    async fn exchange(&mut self, request: Message) -> Result<Message, CallError> {
        // Read replies and signals from one stream so an owner change clears old ids before a new reply is stored.
        let serial = request.primary_header().serial_num();
        let timer = futures::FutureExt::fuse(smol::Timer::after(self.call_timeout));
        futures::pin_mut!(timer);
        select_biased! {
            _ = timer => return Err(CallError::send_timeout()),
            result = self.connection.send(&request).fuse() => result.map_err(CallError::Failed)?,
        }
        loop {
            let message = select_biased! {
                _ = timer => return Err(CallError::ReplyTimeout),
                message = self.messages.next().fuse() => match message {
                    Some(Ok(message)) => message,
                    Some(Err(error)) => {
                        log::debug!("system notification bus disconnected: {error}");
                        return Err(CallError::Disconnected);
                    }
                    None => return Err(CallError::Disconnected),
                },
            };
            if message.header().reply_serial() == Some(serial) {
                return match message.message_type() {
                    Type::MethodReturn => Ok(message),
                    Type::Error => Err(CallError::Failed(message.into())),
                    _ => continue,
                };
            }
            self.handle_message(&message);
        }
    }

    fn handle_signal(&mut self, message: &Message) {
        let header = message.header();
        let Some(member) = header.member().map(|name| name.as_str()) else {
            return;
        };
        if member == "NameOwnerChanged"
            && header.interface().is_some_and(|interface| interface == DBUS)
            && header.path().is_some_and(|path| path == DBUS_PATH)
            && header.sender().is_some_and(|sender| sender == DBUS)
            && let Ok((SERVICE, _, new_owner)) = message.body().deserialize::<(&str, &str, &str)>()
        {
            if matches!(self.owner, Owner::Present(_)) {
                self.pending = Pending::default();
            }
            if new_owner.is_empty() {
                self.owner = Owner::Absent;
            } else if let Ok(owner) = OwnedUniqueName::try_from(new_owner.to_owned()) {
                self.owner = Owner::Present(owner);
                self.live = Live::default();
            }
            return;
        }

        let Some(sender) = header.sender() else { return };
        let valid_sender = match &self.owner {
            Owner::Unknown => true,
            Owner::Absent => false,
            Owner::Present(owner) => sender == &**owner,
        };
        if !valid_sender
            || !header.interface().is_some_and(|interface| interface == SERVICE)
            || !header.path().is_some_and(|path| path == PATH)
        {
            return;
        }

        let body = message.body();
        let signal = match member {
            "ActionInvoked" => body
                .deserialize::<(u32, String)>()
                .map(|(id, action)| (id, SignalKind::Action(action))),
            "NotificationClosed" => body
                .deserialize::<(u32, u32)>()
                .map(|(id, _reason)| (id, SignalKind::Closed)),
            _ => return,
        };
        if let Ok((id, kind)) = signal {
            let signal = Signal {
                id,
                kind,
                sender: sender.to_owned().into(),
            };
            if !self.live.contains(id) && self.pending.buffer(&signal) {
                return;
            }
            self.deliver_signal(signal);
        }
    }

    fn deliver_signal(&mut self, signal: Signal) {
        let Some(entry) = self.live.remove(signal.id) else {
            log::debug!("ignored signal for unknown system notification {}", signal.id);
            return;
        };
        if let SignalKind::Action(action) = signal.kind {
            if let Some(action_id) = response_action_id(&action, &entry.action_ids) {
                let _ = self.responses.unbounded_send(SystemNotificationResponse {
                    tag: entry.tag,
                    action_id,
                });
            } else {
                log::warn!("system notification returned unknown action {action:?}");
            }
        }
    }
}

enum CallError {
    Failed(ashpd::zbus::Error),
    Disconnected,
    ReplyTimeout,
}

impl CallError {
    fn send_timeout() -> Self {
        Self::Failed(std::io::Error::new(std::io::ErrorKind::TimedOut, "request timed out while sending").into())
    }
}

impl From<ashpd::zbus::Error> for CallError {
    fn from(error: ashpd::zbus::Error) -> Self {
        Self::Failed(error)
    }
}
