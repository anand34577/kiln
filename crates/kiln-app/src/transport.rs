use crate::{
    app::KilnApp,
    components::{text_button, ButtonKind},
    studio::heading,
};
use egui::Ui;
use rumqttc::{AsyncClient, Event, Incoming, MqttOptions, QoS, Transport};

use std::{
    collections::VecDeque,
    sync::mpsc::{sync_channel, Receiver},
    time::Duration,
};
use tokio::task::JoinHandle;

struct Connection {
    client: AsyncClient,
    task: JoinHandle<()>,
    events: Receiver<String>,
}
impl Drop for Connection {
    fn drop(&mut self) {
        self.task.abort();
    }
}
#[derive(Default)]
pub struct Network {
    link: Option<Connection>,
    messages: VecDeque<String>,
    publish: String,
    payload: String,
    password: String,
    token: String,
    deployment: Option<Receiver<String>>,
    confirmed: String,
}
fn key(scope: &str, name: &str) -> anyhow::Result<keyring::Entry> {
    Ok(keyring::Entry::new(
        "kiln.devices",
        &crate::firmware::digest(format!("{scope}/{name}").as_bytes()),
    )?)
}
fn identifier(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 80
        && !name.starts_with(|c: char| c.is_ascii_digit())
        && name
            .bytes()
            .all(|c| c.is_ascii_uppercase() || c == b'_' || c.is_ascii_digit())
}
fn literal(password: &str) -> String {
    password.bytes().map(|b| format!("\\{b:03o}")).collect()
}
fn header(scope: &str, names: &[String]) -> anyhow::Result<tempfile::TempDir> {
    let dir = tempfile::Builder::new().prefix("kiln-").tempdir()?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(dir.path(), std::fs::Permissions::from_mode(0o700))?;
    }
    let mut out = String::from("#pragma once\n");
    for name in names {
        anyhow::ensure!(identifier(name), "Invalid key name");
        let secret = key(scope, name)?.get_password()?;
        out.push_str(&format!("#define {name} \"{}\"\n", literal(&secret)));
    }
    std::fs::write(dir.path().join("kiln_secrets.h"), out)?;
    Ok(dir)
}
fn endpoint(text: &str) -> anyhow::Result<reqwest::Url> {
    let url = reqwest::Url::parse(text)?;
    anyhow::ensure!(
        url.scheme() == "https"
            && url.host().is_some()
            && url.password().is_none()
            && url.username().is_empty()
            && url.query().is_none()
            && url.fragment().is_none(),
        "Use an HTTPS endpoint without credentials, query or fragment"
    );
    Ok(url)
}
async fn deploy(
    url: reqwest::Url,
    token: String,
    bytes: std::sync::Arc<Vec<u8>>,
) -> anyhow::Result<String> {
    let client = reqwest::Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .timeout(Duration::from_secs(120))
        .build()?;
    let mut request = client
        .put(url)
        .header("Content-Type", "application/octet-stream")
        .body(bytes.as_ref().clone());
    if !token.is_empty() {
        request = request.bearer_auth(token);
    }
    let status = request.send().await?.status();
    anyhow::ensure!(status.is_success(), "Device returned {status}");
    Ok(format!(
        "Device accepted the image ({status}). Check its running version after reboot."
    ))
}
fn connect(opts: MqttOptions, topic: String, handle: &tokio::runtime::Handle) -> Connection {
    let (client, mut event_loop) = AsyncClient::new(opts, 24);
    let (tx, events) = sync_channel(128);
    let worker = client.clone();
    let task = handle.spawn(async move {
        loop {
            let text = match event_loop.poll().await {
                Ok(Event::Incoming(Incoming::ConnAck(_))) => {
                    if worker
                        .try_subscribe(topic.clone(), QoS::AtMostOnce)
                        .is_err()
                    {
                        let _ = tx.try_send("Subscription failed".into());
                        break;
                    }
                    "Connected".to_owned()
                }
                Ok(Event::Incoming(Incoming::SubAck(a))) => {
                    format!("Subscription · {:?}", a.return_codes)
                }
                Ok(Event::Incoming(Incoming::Publish(p))) => {
                    let data = &p.payload[..p.payload.len().min(4096)];
                    format!(
                        "{}  {}    {}",
                        chrono::Local::now().format("%H:%M:%S"),
                        p.topic,
                        String::from_utf8_lossy(data)
                    )
                }
                Ok(_) => continue,
                Err(e) => {
                    let _ = tx.try_send(format!("Disconnected · {e}"));
                    break;
                }
            };
            if tx.try_send(text).is_err() {
                break;
            }
        }
    });
    Connection {
        client,
        events,
        task,
    }
}
impl KilnApp {
    pub fn network_tick(&mut self, ctx: &egui::Context) {
        let n = &mut self.studio.net;
        if let Some(link) = &n.link {
            for msg in link.events.try_iter().take(128) {
                n.messages.push_front(msg);
                n.messages.truncate(250);
            }
            if link.task.is_finished() {
                n.link = None;
                self.studio.notice =
                    "MQTT connection ended. Check the broker and message rate.".into();
            }
            ctx.request_repaint_after(Duration::from_millis(150));
        }
        if let Some(rx) = &n.deployment {
            match rx.try_recv() {
                Ok(s) => {
                    self.studio.notice = s;
                    n.deployment = None;
                    self.busy = false;
                }
                Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                    n.deployment = None;
                    self.busy = false;
                    self.studio.notice = "Deployment interrupted".into();
                }
                _ => ctx.request_repaint_after(Duration::from_millis(200)),
            }
        }
    }
    pub fn mqtt_ui(&mut self, ui: &mut Ui) {
        heading(ui,"MQTT inspector","Enter a broker host and a topic filter. Credentials stay in memory for this connection.");
        let cfg = &mut self.studio.cfg;
        let n = &mut self.studio.net;
        ui.add_enabled_ui(n.link.is_none(), |ui| {
            ui.horizontal_wrapped(|ui| {
                ui.add(
                    egui::TextEdit::singleline(&mut cfg.broker)
                        .hint_text("Broker hostname")
                        .desired_width(200.),
                );
                ui.add(egui::DragValue::new(&mut cfg.port).range(1..=65535));
                if ui.checkbox(&mut cfg.tls, "TLS").changed() {
                    cfg.port = if cfg.tls { 8883 } else { 1883 };
                }
            });
            ui.horizontal_wrapped(|ui| {
                ui.label("Subscribe");
                ui.text_edit_singleline(&mut cfg.topic);
            });
            if cfg.tls {
                ui.horizontal_wrapped(|ui| {
                    ui.add(
                        egui::TextEdit::singleline(&mut cfg.user)
                            .hint_text("Username")
                            .desired_width(160.),
                    );
                    ui.add(
                        egui::TextEdit::singleline(&mut n.password)
                            .password(true)
                            .hint_text("Password")
                            .desired_width(160.),
                    );
                });
            } else {
                ui.weak("Plain TCP is unencrypted. Only anonymous connections are allowed.");
            }
        });
        if n.link.is_none() {
            if ui
                .add_enabled(
                    !cfg.broker.trim().is_empty() && !cfg.topic.trim().is_empty(),
                    egui::Button::new("Connect & subscribe"),
                )
                .clicked()
            {
                let mut options = MqttOptions::new(
                    format!("kiln-{}", &uuid::Uuid::new_v4().simple().to_string()[..16]),
                    cfg.broker.trim(),
                    cfg.port,
                );
                options
                    .set_keep_alive(Duration::from_secs(20))
                    .set_max_packet_size(256 * 1024, 256 * 1024);
                if cfg.tls {
                    options.set_transport(Transport::tls_with_default_config());
                    if !cfg.user.is_empty() {
                        options.set_credentials(&cfg.user, std::mem::take(&mut n.password));
                    }
                }
                n.link = Some(connect(options, cfg.topic.clone(), &self.handle));
                n.messages.push_front("Connecting…".into());
            }
        } else if text_button(ui, "Disconnect", ButtonKind::Secondary, true).clicked() {
            n.link = None;
            n.messages.push_front("Disconnected".into());
        }
        ui.horizontal_wrapped(|ui| {
            ui.add(
                egui::TextEdit::singleline(&mut n.publish)
                    .hint_text("Publish topic")
                    .desired_width(160.),
            );
            ui.add(
                egui::TextEdit::singleline(&mut n.payload)
                    .hint_text("Payload")
                    .desired_width(180.),
            );
            if text_button(
                ui,
                "Publish",
                ButtonKind::Secondary,
                n.link.is_some() && !n.publish.is_empty() && !n.publish.contains(['+', '#']),
            )
            .clicked()
            {
                if let Some(link) = &n.link {
                    if let Err(e) = link.client.try_publish(
                        &n.publish,
                        QoS::AtMostOnce,
                        false,
                        n.payload.as_bytes(),
                    ) {
                        self.studio.notice = e.to_string();
                    }
                }
            }
            if text_button(ui, "Clear", ButtonKind::Quiet, true).clicked() {
                n.messages.clear();
            }
        });
        ui.separator();
        for msg in &n.messages {
            ui.monospace(msg);
        }
    }
    pub fn ota_ui(&mut self, ui: &mut Ui) {
        heading(ui,"Deploy over HTTPS","For devices accepting a raw firmware image via PUT. Check the target and endpoint before sending.");
        let s = &mut self.studio;
        let n = &mut s.net;
        if n.deployment.is_some() {
            ui.spinner();
            ui.label("Sending firmware…");
            return;
        }
        let image = &self.builds.image;
        let bins: Vec<_> = image
            .binaries
            .keys()
            .filter(|x| {
                x.ends_with(".bin")
                    && !x.contains("bootloader")
                    && !x.contains("partition")
                    && !x.contains("merged")
            })
            .collect();
        if bins.is_empty() {
            ui.weak("This build has no application .bin image.");
            return;
        }
        if bins.len() == 1 {
            s.selected_bin = bins[0].clone();
        }
        for name in bins {
            ui.radio_value(&mut s.selected_bin, name.clone(), name);
        }
        ui.add(
            egui::TextEdit::singleline(&mut s.cfg.endpoint)
                .hint_text("https://device.example/firmware"),
        );
        ui.add(
            egui::TextEdit::singleline(&mut n.token)
                .password(true)
                .hint_text("Optional one-use bearer token"),
        );
        let signature = format!("{} {} {}", s.cfg.endpoint, s.selected_bin, image.created);
        if n.confirmed != signature {
            s.confirm = false;
            n.confirmed = signature;
        }
        ui.checkbox(
            &mut s.confirm,
            "I verified the device, image and recovery procedure",
        );
        if ui
            .add_enabled(
                s.confirm
                    && !self.busy
                    && !self.agent_busy
                    && !self.packages.running
                    && image.binaries.contains_key(&s.selected_bin),
                egui::Button::new("Deploy firmware"),
            )
            .clicked()
        {
            match endpoint(&s.cfg.endpoint) {
                Err(e) => s.notice = e.to_string(),
                Ok(url) => {
                    let (tx, rx) = sync_channel(1);
                    n.deployment = Some(rx);
                    self.busy = true;
                    let bytes = image.binaries[&s.selected_bin].clone();
                    let token = std::mem::take(&mut n.token);
                    s.confirm = false;
                    self.handle.spawn(async move {
                        let _ = tx.send(
                            deploy(url, token, bytes)
                                .await
                                .unwrap_or_else(|e| e.to_string()),
                        );
                    });
                }
            }
        }
    }
    pub fn vault_ui(&mut self, ui: &mut Ui) {
        heading(ui,"Project secrets","Store values in your operating system keychain. Use uppercase names like WIFI_PASSWORD.");
        let s = &mut self.studio;
        ui.horizontal_wrapped(|ui| {
            ui.add(
                egui::TextEdit::singleline(&mut s.key)
                    .hint_text("NAME")
                    .desired_width(160.),
            );
            ui.add(
                egui::TextEdit::singleline(&mut s.value)
                    .password(true)
                    .hint_text("Value")
                    .desired_width(160.),
            );
            if ui
                .add_enabled(
                    identifier(&s.key) && !s.value.is_empty(),
                    egui::Button::new("Store"),
                )
                .clicked()
            {
                match key(&s.scope, &s.key).and_then(|k| Ok(k.set_password(&s.value)?)) {
                    Ok(()) => {
                        if !s.cfg.keys.contains(&s.key) {
                            s.cfg.keys.push(s.key.clone());
                        }
                        s.value.clear();
                        s.key.clear();
                        s.notice = "Saved in system keychain".into();
                    }
                    Err(e) => s.notice = e.to_string(),
                }
            }
        });
        for name in s.cfg.keys.clone() {
            ui.horizontal(|ui| {
                ui.monospace(&name);
                if text_button(ui, "Remove", ButtonKind::Quiet, true).clicked() {
                    match key(&s.scope, &name).and_then(|k| match k.delete_credential() {
                        Ok(()) | Err(keyring::Error::NoEntry) => Ok(()),
                        Err(e) => Err(e.into()),
                    }) {
                        Ok(()) => s.cfg.keys.retain(|k| k != &name),
                        Err(e) => s.notice = e.to_string(),
                    }
                }
            });
        }
        heading(ui,"Use in trusted firmware","Include the generated header in your source. Only the buttons here expose keys to this build and its tools. Firmware and debug files may contain the values.");
        ui.code("#include <kiln_secrets.h>");
        ui.weak("Requires a compiler that honors CPLUS_INCLUDE_PATH. A temporary header is removed when the job ends.");
        let enabled = !self.studio.cfg.keys.is_empty()
            && !self.busy
            && !self.agent_busy
            && !self.packages.running;
        ui.horizontal_wrapped(|ui| {
            for (label, upload) in [
                ("Verify with secrets", false),
                ("Upload with secrets", true),
            ] {
                if ui.add_enabled(enabled, egui::Button::new(label)).clicked() {
                    match header(&self.studio.scope, &self.studio.cfg.keys) {
                        Ok(h) => {
                            self.builds.header = Some(h);
                            self.run_build(upload);
                            self.builds.header = None;
                        }
                        Err(e) => self.studio.notice = e.to_string(),
                    }
                }
            }
        });
    }
}
#[test]
fn transport_boundaries() {
    assert!(endpoint("http://localhost/update").is_err());
    assert!(endpoint("https://user:pass@device/update").is_err());
    assert!(endpoint("https://device/update").is_ok());
    assert!(!identifier("1_BAD"));
    assert!(identifier("WIFI_KEY"));
    assert_eq!(literal("a\""), "\\141\\042");
}

#[tokio::test]
async fn mqtt_local_publish_and_subscribe() {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::{TcpListener, TcpStream};
    async fn packet(s: &mut TcpStream) -> (u8, Vec<u8>) {
        let kind = s.read_u8().await.unwrap();
        let len = s.read_u8().await.unwrap();
        let mut data = vec![0; len as usize];
        s.read_exact(&mut data).await.unwrap();
        (kind, data)
    }
    tokio::time::timeout(Duration::from_secs(5), async {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let opts = MqttOptions::new(
            "kiln-test",
            "127.0.0.1",
            listener.local_addr().unwrap().port(),
        );
        let conn = connect(opts, "test/#".into(), &tokio::runtime::Handle::current());
        let (mut s, _) = listener.accept().await.unwrap();
        assert_eq!(packet(&mut s).await.0, 16);
        s.write_all(&[32, 2, 0, 0]).await.unwrap();
        let (kind, b) = packet(&mut s).await;
        assert_eq!(kind, 130);
        assert!(b.windows(6).any(|x| x == b"test/#"));
        s.write_all(&[144, 3, b[0], b[1], 0]).await.unwrap();
        conn.client
            .try_publish("test/a", QoS::AtMostOnce, false, b"ok".as_slice())
            .unwrap();
        let (kind, data) = packet(&mut s).await;
        assert_eq!(kind, 48);
        assert_eq!(data, b"\0\x06test/aok");
        s.write_all(&[48, 10]).await.unwrap();
        s.write_all(&data).await.unwrap();
        loop {
            if conn.events.try_iter().any(|m| m.contains("test/a    ok")) {
                break;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .unwrap();
}
#[test]
#[ignore = "writes a disposable test entry to the OS credential store"]
fn vault_round_trip() {
    let scope = uuid::Uuid::new_v4().to_string();
    let entry = key(&scope, "TEST_KEY").unwrap();
    entry.set_password("test").unwrap();
    let result = header(&scope, &["TEST_KEY".into()]);
    entry.delete_credential().unwrap();
    let dir = result.unwrap();
    let file = dir.path().join("kiln_secrets.h");
    assert!(std::fs::read_to_string(&file)
        .unwrap()
        .contains(&literal("test")));
    drop(dir);
    assert!(!file.exists());
}

#[tokio::test]
async fn ota_request_body_and_status() {
    use tokio::{
        io::{AsyncReadExt, AsyncWriteExt},
        net::TcpListener,
    };
    let server = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url =
        reqwest::Url::parse(&format!("http://{}/firmware", server.local_addr().unwrap())).unwrap();
    let device = tokio::spawn(async move {
        let (mut stream, _) = server.accept().await.unwrap();
        let mut data = vec![];
        while data.len() < 8192 && !data.ends_with(b"\r\n\r\nabc") {
            data.push(stream.read_u8().await.unwrap());
        }
        let request = String::from_utf8(data).unwrap();
        assert!(request.starts_with("PUT /firmware HTTP/1.1"));
        assert!(request.contains("Bearer sample-token"));
        assert!(request.ends_with("abc"));
        stream
            .write_all(b"HTTP/1.1 202 Accepted\r\nContent-Length: 0\r\n\r\n")
            .await
            .unwrap();
    });
    let answer = tokio::time::timeout(
        Duration::from_secs(5),
        deploy(
            url,
            "sample-token".into(),
            std::sync::Arc::new(b"abc".to_vec()),
        ),
    )
    .await
    .unwrap()
    .unwrap();
    assert!(answer.contains("202"));
    device.await.unwrap();
}
