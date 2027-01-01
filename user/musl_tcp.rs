use std::io::{Read, Write};
use std::net::TcpStream;

fn main() {
    let mut stream = TcpStream::connect("10.0.2.2:19713").expect("tcp connect");
    stream
        .write_all(b"ping from guest\n")
        .expect("tcp write");
    let mut reply = [0u8; 14];
    stream.read_exact(&mut reply).expect("tcp read");
    let text = core::str::from_utf8(&reply).unwrap_or("");
    if text.starts_with("pong to guest") {
        println!("tcp user ok");
    } else {
        println!("tcp user bad reply");
    }
}
