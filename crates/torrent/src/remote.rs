//! The interface's hold on mpv.
//!
//! mpv answers a command only once its playback loop is free, which can take a
//! while with a slow source. So the interface never waits for it: orders go to
//! a thread of their own, which passes them on in order.

use std::sync::mpsc::{Receiver, Sender, channel};

use crate::subtitle_switch::{Show, SubtitleLine};
use libmpv2::Mpv;

/// A property's new value.
#[derive(Debug, Clone, PartialEq)]
pub enum Value {
    /// On or off.
    Flag(bool),
    /// A whole number, such as a track's id.
    Int(i64),
    /// Any number.
    Number(f64),
    /// A word.
    Text(String),
}

impl From<bool> for Value {
    fn from(value: bool) -> Self {
        Self::Flag(value)
    }
}

impl From<i64> for Value {
    fn from(value: i64) -> Self {
        Self::Int(value)
    }
}

impl From<f64> for Value {
    fn from(value: f64) -> Self {
        Self::Number(value)
    }
}

impl From<&str> for Value {
    fn from(value: &str) -> Self {
        Self::Text(value.to_owned())
    }
}

#[derive(Debug, Clone, PartialEq)]
enum Order {
    Set(String, Value),
    Command(String, Vec<String>),
}

impl Order {
    /// Whether `next`, sent right after this, leaves nothing of it: the same
    /// property set again, or another seek to a fixed place.
    fn replaced_by(&self, next: &Self) -> bool {
        match (self, next) {
            (Self::Set(a, _), Self::Set(b, _)) => a == b,
            (Self::Command(a, from), Self::Command(b, to)) => {
                a == "seek" && b == "seek" && is_absolute(from) && is_absolute(to)
            }
            _ => false,
        }
    }
}

fn is_absolute(seek: &[String]) -> bool {
    seek.get(1)
        .is_some_and(|flags| flags.starts_with("absolute"))
}

/// Drops the orders the next one replaces, so orders that piled up while mpv
/// was busy (dragging along the seek bar) don't play out one by one.
fn without_replaced(orders: Vec<Order>) -> Vec<Order> {
    let mut kept: Vec<Order> = Vec::with_capacity(orders.len());
    for order in orders {
        if kept.last().is_some_and(|last| last.replaced_by(&order)) {
            kept.pop();
        }
        kept.push(order);
    }
    kept
}

/// Sends mpv orders without waiting for them.
#[derive(Clone)]
pub struct Remote {
    mpv: &'static Mpv,
    orders: Sender<Order>,
    subtitles: SubtitleLine,
}

impl Remote {
    /// Starts the thread that passes orders on to `mpv`.
    ///
    /// # Errors
    ///
    /// Fails when the system can't start a thread.
    pub fn new(mpv: &'static Mpv, subtitles: SubtitleLine) -> std::io::Result<Self> {
        let (orders, inbox) = channel();
        std::thread::Builder::new()
            .name("mpv-orders".to_owned())
            .spawn(move || pass_on(mpv, &inbox))?;
        Ok(Self {
            mpv,
            orders,
            subtitles,
        })
    }

    /// Sets a property. mpv reports the change through `PlayerState`.
    pub fn set_property(&self, name: &str, value: impl Into<Value>) {
        let value = value.into();
        if SubtitleLine::handles(name) {
            match value {
                Value::Int(id) => self.subtitles.set(name, Show::Track(id)),
                Value::Text(word) => self.subtitles.set(name, Show::Word(word)),
                Value::Flag(_) | Value::Number(_) => {}
            }
            return;
        }
        self.send(Order::Set(name.to_owned(), value));
    }

    /// Runs a command.
    pub fn command(&self, name: &str, args: &[&str]) {
        let args = args.iter().map(|&a| a.to_owned()).collect();
        self.send(Order::Command(name.to_owned(), args));
    }

    /// mpv itself, for reading. This does wait for mpv: only for the stats
    /// overlay.
    #[must_use]
    pub const fn mpv(&self) -> &'static Mpv {
        self.mpv
    }

    fn send(&self, order: Order) {
        if self.orders.send(order).is_err() {
            tracing::warn!("the player's order thread has stopped");
        }
    }
}

fn pass_on(mpv: &Mpv, inbox: &Receiver<Order>) {
    while let Ok(first) = inbox.recv() {
        let waiting = std::iter::once(first).chain(inbox.try_iter()).collect();
        for order in without_replaced(waiting) {
            if matches!(&order, Order::Set(name, _) if name == "aid") {
                crate::player::hold_on(mpv);
            }
            let done = match &order {
                Order::Set(name, Value::Flag(v)) => mpv.set_property(name, *v),
                Order::Set(name, Value::Int(v)) => mpv.set_property(name, *v),
                Order::Set(name, Value::Number(v)) => mpv.set_property(name, *v),
                Order::Set(name, Value::Text(v)) => mpv.set_property(name, v.as_str()),
                Order::Command(name, args) => {
                    let args: Vec<&str> = args.iter().map(String::as_str).collect();
                    mpv.command(name, &args)
                }
            };
            if let Err(e) = done {
                // Usual when nothing is playing; no file names in the log.
                let what = match &order {
                    Order::Set(name, _) | Order::Command(name, _) => name,
                };
                tracing::debug!(what, error = %e, "mpv refused an order");
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn seek(to: &str, flags: &str) -> Order {
        Order::Command("seek".to_owned(), vec![to.to_owned(), flags.to_owned()])
    }

    fn volume(to: f64) -> Order {
        Order::Set("volume".to_owned(), Value::Number(to))
    }

    #[test]
    fn only_the_last_of_a_drag_is_sent() {
        let drag = vec![
            seek("10", "absolute+keyframes"),
            seek("20", "absolute+keyframes"),
            seek("30", "absolute+exact"),
        ];
        assert_eq!(without_replaced(drag), [seek("30", "absolute+exact")]);
        assert_eq!(
            without_replaced(vec![volume(10.0), volume(20.0)]),
            [volume(20.0)]
        );
    }

    #[test]
    fn steps_all_count() {
        let steps = vec![seek("10", "relative"), seek("10", "relative")];
        assert_eq!(without_replaced(steps.clone()), steps);
        let mixed = vec![seek("60", "absolute"), seek("10", "relative")];
        assert_eq!(without_replaced(mixed.clone()), mixed);
        let toggles = vec![
            Order::Command("cycle".to_owned(), vec!["pause".to_owned()]),
            Order::Command("cycle".to_owned(), vec!["pause".to_owned()]),
        ];
        assert_eq!(without_replaced(toggles.clone()), toggles);
    }

    #[test]
    fn order_is_kept_between_different_orders() {
        let orders = vec![volume(10.0), seek("5", "absolute"), volume(20.0)];
        assert_eq!(without_replaced(orders.clone()), orders);
    }
}
