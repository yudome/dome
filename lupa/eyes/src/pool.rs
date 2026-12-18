use std::sync::mpsc::{Sender, channel};
use std::sync::{Arc, Mutex};
use std::thread::{Builder, JoinHandle};

pub(crate) type Job = Box<dyn FnOnce() + Send + 'static>;

pub(crate) struct JobPool {
    tx: Option<Sender<Option<Job>>>,
    joins: Vec<JoinHandle<()>>,
}

impl JobPool {
    pub(crate) fn new(threads: usize, name: &str) -> Self {
        let (tx, rx) = channel::<Option<Job>>();
        let rx = Arc::new(Mutex::new(rx));
        let mut joins = Vec::with_capacity(threads);
        for index in 0..threads {
            let rx = Arc::clone(&rx);
            let name = format!("{name}-{index}");
            joins.push(
                Builder::new()
                    .name(name)
                    .spawn(move || {
                        loop {
                            let job = match rx.lock().expect("eyes pool mutex").recv() {
                                Ok(Some(job)) => job,
                                _ => break,
                            };
                            job();
                        }
                    })
                    .expect("spawn eyes pool worker"),
            );
        }
        Self {
            tx: Some(tx),
            joins,
        }
    }

    pub(crate) fn submit(&self, job: Job) -> std::result::Result<(), Job> {
        match self.tx.as_ref() {
            Some(tx) => tx.send(Some(job)).map_err(|error| error.0.expect("sent job")),
            None => Err(job),
        }
    }
}

impl Drop for JobPool {
    fn drop(&mut self) {
        if let Some(tx) = self.tx.take() {
            for _ in 0..self.joins.len() {
                let _ = tx.send(None);
            }
        }
        for join in self.joins.drain(..) {
            let _ = join.join();
        }
    }
}

pub(crate) fn with_thread_local<R>(
    pool: &'static std::thread::LocalKey<std::cell::RefCell<Option<JobPool>>>,
    threads: usize,
    name: &str,
    run: impl FnOnce(&JobPool) -> R,
) -> R {
    pool.with(|cell| {
        let mut slot = cell.borrow_mut();
        let pool = slot.get_or_insert_with(|| JobPool::new(threads, name));
        run(pool)
    })
}

pub(crate) fn with_shared<R>(
    pool: &'static Mutex<Option<JobPool>>,
    threads: usize,
    name: &str,
    run: impl FnOnce(&JobPool) -> R,
) -> R {
    let mut slot = pool.lock().expect("eyes pool lock");
    let pool = slot.get_or_insert_with(|| JobPool::new(threads, name));
    run(pool)
}
