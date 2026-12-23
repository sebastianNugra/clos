//! Tries the encrypted connection from the development machine:
//! `cargo run -p clos-chat --example connect -- <host>`

use std::io::{Read, Write};
use std::net::TcpStream;
use std::time::{Instant, SystemTime, UNIX_EPOCH};

use clos_chat::tls::{Connection, Transport, configuration};

struct Socket(TcpStream);

impl Transport for Socket {
    fn receive(&mut self, buffer: &mut [u8]) -> Result<usize, String> {
        self.0.read(buffer).map_err(|error| error.to_string())
    }

    fn send(&mut self, data: &[u8]) -> Result<(), String> {
        self.0.write_all(data).map_err(|error| error.to_string())
    }
}

fn main() {
    let host = std::env::args().nth(1).expect("a host name");
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_secs();
    let start = Instant::now();
    let socket = Socket(TcpStream::connect((host.as_str(), 443)).unwrap());
    let result = Connection::open(socket, configuration(now, None).unwrap(), &host);
    let mut connection = match result {
        Ok(connection) => connection,
        Err(error) => {
            println!("refused: {error}");
            return;
        }
    };
    println!("verified {host} in {:?}", start.elapsed());
    let request = format!("GET / HTTP/1.1\r\nHost: {host}\r\nConnection: close\r\n\r\n");
    connection.write_all(request.as_bytes()).unwrap();
    let answer = String::from_utf8_lossy(&connection.read().unwrap()).into_owned();
    println!("{}", answer.lines().next().unwrap_or(""));
}
