use std::io;
use std::os::fd::IntoRawFd;

use lupa_core::ring::{Consumer, Producer, Ring};
use rustix::io::dup;

use crate::event::Event;

pub struct EventProducer {
    inner: Producer<Event>,
}

impl EventProducer {
    pub fn push(&mut self, event: Event) -> bool {
        self.inner.push(event)
    }

    pub fn notify(&self) {
        self.inner.notify();
    }
}

pub struct Timeline {
    capacity: usize,
    consumers: Vec<Consumer<Event>>,
    history: Vec<Event>,
    pending: Vec<Event>,
    scratch: Vec<Event>,
}

impl Timeline {
    pub fn new(capacity: usize) -> io::Result<Self> {
        if capacity == 0 || !capacity.is_power_of_two() {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "invalid timeline capacity",
            ));
        }
        Ok(Self {
            capacity,
            consumers: Vec::new(),
            history: Vec::new(),
            pending: Vec::new(),
            scratch: Vec::new(),
        })
    }

    pub fn add_producer(&mut self) -> io::Result<EventProducer> {
        let ring = Ring::<Event>::create(self.capacity)?;
        let shm = dup(ring.shm_fd())?.into_raw_fd();
        let event = dup(ring.event_fd())?.into_raw_fd();
        let consumer = unsafe { Ring::<Event>::from_raw_fds(shm, event)? }.into_consumer();
        self.consumers.push(consumer);
        Ok(EventProducer {
            inner: ring.into_producer(),
        })
    }

    pub fn producer_count(&self) -> usize {
        self.consumers.len()
    }

    fn sync(&mut self) {
        self.pending.clear();
        for consumer in &mut self.consumers {
            while let Some(event) = consumer.pop() {
                self.pending.push(event);
            }
        }
        if self.pending.is_empty() {
            return;
        }
        self.pending.sort_by_key(Event::timestamp);
        self.scratch.clear();
        let mut i = 0;
        let mut j = 0;
        while i < self.history.len() && j < self.pending.len() {
            if self.history[i].timestamp() <= self.pending[j].timestamp() {
                self.scratch.push(self.history[i]);
                i += 1;
            } else {
                self.scratch.push(self.pending[j]);
                j += 1;
            }
        }
        while i < self.history.len() {
            self.scratch.push(self.history[i]);
            i += 1;
        }
        while j < self.pending.len() {
            self.scratch.push(self.pending[j]);
            j += 1;
        }
        std::mem::swap(&mut self.history, &mut self.scratch);
    }

    pub fn window(&mut self, t0_ns: u64, t1_ns: u64) -> std::slice::Iter<'_, Event> {
        self.sync();
        let start = self.history.partition_point(|e| e.timestamp() < t0_ns);
        let end = self.history.partition_point(|e| e.timestamp() < t1_ns);
        self.history[start..end.max(start)].iter()
    }

    pub fn len(&mut self) -> usize {
        self.sync();
        self.history.len()
    }

    pub fn is_empty(&mut self) -> bool {
        self.len() == 0
    }

    pub fn prune_before(&mut self, t_ns: u64) {
        self.sync();
        let count = self.history.partition_point(|e| e.timestamp() < t_ns);
        if count > 0 {
            self.history.drain(..count);
        }
    }
}
