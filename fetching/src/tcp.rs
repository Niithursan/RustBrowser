//! A connection that another thread can end at any time.
//!
//! `ureq` has one of its own, but on Windows shutting that down does not wake a thread
//! that already waits for the server: the thread stays until the server says something,
//! and one page could leave hundreds of them behind. Waiting with a limit in many short
//! turns is no way out, as Windows may lose what arrives just when one passes. So here
//! nothing waits inside the system: the thread looks, and sleeps in between.

use std::io::{self, Read, Write};
use std::net::{SocketAddr, TcpStream};
use std::sync::{Arc, Weak};
use std::thread;
use std::time::{Duration, Instant};
use ureq::Error;
use ureq::config::Config;
use ureq::unversioned::transport::{
    Buffers, LazyBuffers, NextTimeout, ShutdownHandle, Transport, time,
};

/// How long to sleep before looking again: a tenth of the time waited so far, so that
/// little is lost, but within these.
const SHORTEST: Duration = Duration::from_millis(1);
const LONGEST: Duration = Duration::from_millis(20);

#[derive(Debug)]
pub struct Tcp {
    /// Shared only with the handle that shuts it down.
    stream: Arc<TcpStream>,
    buffers: LazyBuffers,
}

impl Tcp {
    /// Connecting itself ends only by itself.
    pub fn connect(address: SocketAddr, limit: NextTimeout, config: &Config) -> Result<Tcp, Error> {
        let stream = match limit.after {
            time::Duration::Exact(limit) => TcpStream::connect_timeout(&address, limit),
            time::Duration::NotHappening => TcpStream::connect(address),
        };
        let stream = stream.map_err(|error| match error.kind() {
            io::ErrorKind::TimedOut | io::ErrorKind::WouldBlock => Error::Timeout(limit.reason),
            _ => Error::Io(error),
        })?;
        stream.set_nodelay(true)?;
        stream.set_nonblocking(true)?;
        Ok(Tcp {
            stream: Arc::new(stream),
            buffers: LazyBuffers::new(config.input_buffer_size(), config.output_buffer_size()),
        })
    }

    /// Ends the connection from another thread. Whatever is tried after that fails.
    pub fn handle(&self) -> Weak<dyn ShutdownHandle> {
        Arc::<TcpStream>::downgrade(&self.stream) as Weak<dyn ShutdownHandle>
    }
}

/// Tries this until it need not wait any more.
fn when_ready(
    limit: NextTimeout,
    mut attempt: impl FnMut() -> io::Result<usize>,
) -> Result<usize, Error> {
    let start = Instant::now();
    loop {
        let waited = start.elapsed();
        let mut sleep = (waited / 10).clamp(SHORTEST, LONGEST);
        // First, so that nothing is sent or read any more once the time is up.
        if let time::Duration::Exact(after) = limit.after {
            let left = after.saturating_sub(waited);
            if left.is_zero() {
                return Err(Error::Timeout(limit.reason));
            }
            sleep = sleep.min(left);
        }
        match attempt() {
            Err(error) if error.kind() == io::ErrorKind::WouldBlock => thread::sleep(sleep),
            Err(error) if error.kind() == io::ErrorKind::Interrupted => {}
            done => return Ok(done?),
        }
    }
}

impl Transport for Tcp {
    fn buffers(&mut self) -> &mut dyn Buffers {
        &mut self.buffers
    }

    fn transmit_output(&mut self, amount: usize, timeout: NextTimeout) -> Result<(), Error> {
        let mut rest = &self.buffers.output()[..amount];
        while !rest.is_empty() {
            let sent = when_ready(timeout.for_write(), || (&*self.stream).write(rest))?;
            if sent == 0 {
                return Err(Error::Io(io::ErrorKind::WriteZero.into()));
            }
            rest = &rest[sent..];
        }
        Ok(())
    }

    fn await_input(&mut self, timeout: NextTimeout) -> Result<bool, Error> {
        let free = self.buffers.input_append_buf();
        let amount = when_ready(timeout.for_read(), || (&*self.stream).read(free))?;
        self.buffers.input_appended(amount);
        Ok(amount > 0)
    }

    /// Whether the server has neither left nor said anything that nobody asked for.
    fn is_open(&mut self) -> bool {
        let looked = self.stream.peek(&mut [0]);
        matches!(looked, Err(error) if error.kind() == io::ErrorKind::WouldBlock)
    }
}
