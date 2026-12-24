//! A small MQTT 3.1.1 client for looking at messages: subscribe to one topic
//! and publish, without delivery guarantees. Certificates are checked by the
//! operating system, as for every other connection.

use std::{sync::Arc, time::Duration};

use tokio::{
    io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt},
    net::TcpStream,
    sync::mpsc,
    task::JoinHandle,
};
use tokio_rustls::rustls::{pki_types::ServerName, ClientConfig};

/// The largest packet read or sent.
const MAX_PACKET: usize = 256 * 1024;
const KEEP_ALIVE: Duration = Duration::from_secs(20);
const PATIENCE: Duration = Duration::from_secs(15);

pub(crate) struct Options {
    pub id: String,
    pub host: String,
    pub port: u16,
    pub tls: bool,
    /// Name and password. Only sent over TLS.
    pub login: Option<(String, String)>,
    pub topic: String,
}

pub(crate) enum News {
    Connected,
    /// What the broker answered to the subscription.
    Subscribed(bool),
    Message {
        topic: String,
        payload: Vec<u8>,
    },
}

/// Publishes through a running connection.
#[derive(Clone)]
pub(crate) struct Publisher(mpsc::Sender<Vec<u8>>);

impl Publisher {
    pub fn publish(&self, topic: &str, payload: &[u8]) -> Result<(), String> {
        let mut body = Vec::with_capacity(topic.len() + payload.len() + 2);
        text(&mut body, topic)?;
        body.extend_from_slice(payload);
        let packet = packet(0x30, &body)?;
        self.0
            .try_send(packet)
            .map_err(|_| "The connection is busy or closed. Try again.".into())
    }
}

/// Connect in the background. `news` hears everything until it returns false;
/// the task ends with the reason the connection did.
pub(crate) fn start(
    options: Options,
    handle: &tokio::runtime::Handle,
    news: impl FnMut(News) -> bool + Send + 'static,
) -> (Publisher, JoinHandle<Result<(), String>>) {
    let (sender, outgoing) = mpsc::channel(24);
    let task = handle.spawn(run(options, outgoing, news));
    (Publisher(sender), task)
}

async fn run(
    options: Options,
    outgoing: mpsc::Receiver<Vec<u8>>,
    news: impl FnMut(News) -> bool,
) -> Result<(), String> {
    let address = (options.host.as_str(), options.port);
    let stream = tokio::time::timeout(PATIENCE, TcpStream::connect(address))
        .await
        .map_err(|_| "The broker did not answer.".to_owned())?
        .map_err(|error| kiln_core::text::plain_io(&error))?;
    if !options.tls {
        return talk(stream, &options, outgoing, news).await;
    }
    use rustls_platform_verifier::ConfigVerifierExt;
    let config = ClientConfig::with_platform_verifier().map_err(|error| error.to_string())?;
    let name = ServerName::try_from(options.host.clone())
        .map_err(|_| "This is not a valid broker name.".to_owned())?;
    let secure = tokio_rustls::TlsConnector::from(Arc::new(config)).connect(name, stream);
    let stream = tokio::time::timeout(PATIENCE, secure)
        .await
        .map_err(|_| "The broker did not answer.".to_owned())?
        .map_err(|error| format!("The secure connection failed: {error}"))?;
    talk(stream, &options, outgoing, news).await
}

async fn talk(
    stream: impl AsyncRead + AsyncWrite + Send,
    options: &Options,
    mut outgoing: mpsc::Receiver<Vec<u8>>,
    mut news: impl FnMut(News) -> bool,
) -> Result<(), String> {
    let io = |error: std::io::Error| match error.kind() {
        std::io::ErrorKind::UnexpectedEof => "The broker closed the connection.".to_owned(),
        _ => kiln_core::text::plain_io(&error),
    };
    let (mut reader, mut writer) = tokio::io::split(stream);
    writer.write_all(&hello(options)?).await.map_err(io)?;
    writer.flush().await.map_err(io)?;

    // Reading can stop halfway through a packet, so it has a task of its own.
    let (packets, mut incoming) = mpsc::channel(16);
    let read = async move {
        loop {
            let packet = receive(&mut reader).await;
            let last = packet.is_err();
            if packets.send(packet).await.is_err() || last {
                break;
            }
        }
        // Wait to be dropped with the rest.
        std::future::pending::<()>().await;
    };
    let work = async {
        let mut quiet = 0;
        let mut beat = tokio::time::interval(KEEP_ALIVE);
        beat.tick().await;
        loop {
            tokio::select! {
                received = incoming.recv() => {
                    quiet = 0;
                    let Some(received) = received else { return Ok(()) };
                    let (kind, body) = received.map_err(io)?;
                    let go_on = match kind >> 4 {
                        2 => {
                            refused(body.get(1).copied().unwrap_or(255))?;
                            let mut subscribe = vec![0, 1];
                            text(&mut subscribe, &options.topic)?;
                            subscribe.push(0);
                            writer.write_all(&packet(0x82, &subscribe)?).await.map_err(io)?;
                            news(News::Connected)
                        }
                        3 => match message(kind, &body) {
                            Some(message) => news(message),
                            None => return Err("The broker sent a broken message.".into()),
                        },
                        9 => news(News::Subscribed(body.get(2).is_some_and(|code| *code < 3))),
                        _ => true,
                    };
                    if !go_on {
                        return Ok(());
                    }
                }
                Some(ready) = outgoing.recv() => writer.write_all(&ready).await.map_err(io)?,
                _ = beat.tick() => {
                    quiet += 1;
                    if quiet > 2 {
                        return Err("The broker stopped answering.".into());
                    }
                    writer.write_all(&[0xc0, 0]).await.map_err(io)?;
                }
            }
            writer.flush().await.map_err(io)?;
        }
    };
    tokio::select! {
        result = work => result,
        () = read => Ok(()),
    }
}

fn hello(options: &Options) -> Result<Vec<u8>, String> {
    let mut body = Vec::new();
    text(&mut body, "MQTT")?;
    let login = options.login.as_ref().filter(|_| options.tls);
    // A clean session, with a name and password when there are any.
    let flags = if login.is_some() { 0xc2 } else { 0x02 };
    body.extend([4, flags]);
    body.extend((KEEP_ALIVE.as_secs() as u16 * 2).to_be_bytes());
    text(&mut body, &options.id)?;
    if let Some((name, password)) = login {
        text(&mut body, name)?;
        text(&mut body, password)?;
    }
    packet(0x10, &body)
}

fn refused(code: u8) -> Result<(), String> {
    Err(match code {
        0 => return Ok(()),
        1 => "The broker does not speak MQTT 3.1.1.",
        2 => "The broker refused the client name.",
        3 => "The broker is not available now.",
        4 => "The user name or password is wrong.",
        5 => "The broker does not allow this connection.",
        _ => "The broker refused the connection.",
    }
    .into())
}

fn message(kind: u8, body: &[u8]) -> Option<News> {
    let length = usize::from(u16::from_be_bytes([*body.first()?, *body.get(1)?]));
    let topic = std::str::from_utf8(body.get(2..2 + length)?).ok()?;
    // Messages with a delivery guarantee carry a number first.
    let start = 2 + length + if kind & 6 == 0 { 0 } else { 2 };
    Some(News::Message {
        topic: topic.to_owned(),
        payload: body.get(start..)?.to_vec(),
    })
}

fn text(body: &mut Vec<u8>, value: &str) -> Result<(), String> {
    let length = u16::try_from(value.len()).map_err(|_| "This text is too long.".to_owned())?;
    body.extend(length.to_be_bytes());
    body.extend_from_slice(value.as_bytes());
    Ok(())
}

/// A packet: its kind, the length seven bits at a time, and the body.
fn packet(kind: u8, body: &[u8]) -> Result<Vec<u8>, String> {
    if body.len() > MAX_PACKET {
        return Err("This message is too large.".into());
    }
    let mut packet = Vec::with_capacity(body.len() + 5);
    packet.push(kind);
    let mut length = body.len();
    loop {
        let digit = (length % 128) as u8;
        length /= 128;
        packet.push(if length > 0 { digit | 128 } else { digit });
        if length == 0 {
            break;
        }
    }
    packet.extend_from_slice(body);
    Ok(packet)
}

async fn receive(reader: &mut (impl AsyncRead + Unpin)) -> std::io::Result<(u8, Vec<u8>)> {
    let broken =
        || std::io::Error::new(std::io::ErrorKind::InvalidData, "The packet is too large.");
    let kind = reader.read_u8().await?;
    let mut length = 0usize;
    for shift in 0..4 {
        let digit = reader.read_u8().await?;
        length |= usize::from(digit & 127) << (7 * shift);
        if digit & 128 == 0 {
            break;
        }
        if shift == 3 {
            return Err(broken());
        }
    }
    if length > MAX_PACKET {
        return Err(broken());
    }
    let mut body = vec![0; length];
    reader.read_exact(&mut body).await?;
    Ok((kind, body))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn packets_keep_their_length_and_large_ones_are_refused() {
        for length in [0, 127, 128, 16_384, MAX_PACKET] {
            let sent = packet(0x30, &vec![7; length]).unwrap();
            let (kind, body) = receive(&mut sent.as_slice()).await.unwrap();
            assert_eq!((kind, body.len()), (0x30, length));
        }
        assert!(packet(0x30, &vec![7; MAX_PACKET + 1]).is_err());
        assert!(receive(&mut [0x30u8, 255, 255, 255, 127].as_slice())
            .await
            .is_err());
        assert!(receive(&mut [0x30u8, 255, 255, 255, 255, 1].as_slice())
            .await
            .is_err());
    }

    #[test]
    fn broken_messages_are_not_read_past_their_end() {
        assert!(message(0x30, &[0]).is_none());
        assert!(message(0x30, &[0, 9, b'a']).is_none());
        assert!(message(0x32, &[0, 1, b'a', 0]).is_none());
        let good = message(0x32, &[0, 1, b'a', 0, 1, b'x']);
        assert!(
            matches!(good, Some(News::Message { topic, payload }) if topic == "a" && payload == b"x")
        );
        assert!(refused(0).is_ok() && refused(4).is_err());
    }

    #[test]
    fn a_password_is_never_sent_without_encryption() {
        let options = |tls| Options {
            id: "kiln".into(),
            host: "localhost".into(),
            port: 1,
            tls,
            login: Some(("me".into(), "secret".into())),
            topic: "#".into(),
        };
        let has = |packet: Vec<u8>| packet.windows(6).any(|part| part == b"secret");
        assert!(has(hello(&options(true)).unwrap()));
        assert!(!has(hello(&options(false)).unwrap()));
    }

    #[tokio::test]
    #[ignore = "talks to a public test broker"]
    async fn a_real_broker_answers_over_tls() {
        let id = uuid::Uuid::new_v4().simple().to_string();
        let topic = format!("test/{id}");
        let (tell, mut heard) = mpsc::unbounded_channel();
        let options = |port| Options {
            id: id[..16].into(),
            host: "test.mosquitto.org".into(),
            port,
            tls: true,
            login: None,
            topic: topic.clone(),
        };
        let handle = tokio::runtime::Handle::current();
        let (publisher, _task) = start(options(8886), &handle, move |news| tell.send(news).is_ok());
        let wait = Duration::from_secs(20);
        loop {
            match tokio::time::timeout(wait, heard.recv())
                .await
                .unwrap()
                .unwrap()
            {
                News::Connected => {}
                News::Subscribed(done) => {
                    assert!(done);
                    publisher.publish(&topic, b"hello").unwrap();
                }
                News::Message { payload, .. } => break assert_eq!(payload, b"hello"),
            }
        }
        // This port uses a certificate no computer trusts.
        let (_, task) = start(options(8883), &handle, |_| true);
        let end = tokio::time::timeout(wait, task).await.unwrap().unwrap();
        assert!(end.unwrap_err().contains("secure connection"));
    }
}
