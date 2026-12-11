//! A request to a loopback address never goes through a proxy the environment names.
//!
//! The crate forbids `unsafe`, and setting a variable of the process takes it. So the probe runs in a
//! child process that was started with the proxy variables: this file's test starts that child, which
//! runs the probe by name.

// Test code: it may unwrap.
#![allow(clippy::expect_used, clippy::unwrap_used)]
#![allow(
    dead_code,
    reason = "each test file shares one support module and uses part of it"
)]

mod support;

use std::net::{SocketAddr, TcpListener};
use std::process::{Command, Output};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use laravel_rust_fcm::{FcmConfig, FcmTransport};
use laravel_rust_fcm_core::{Endpoints, HttpRequest, Transport, TransportError};
use support::{Server, app};
use tokio::io::{AsyncReadExt, AsyncWriteExt};

/// A listener that answers whatever it is asked, as a proxy answers, and counts what arrived.
struct StandIn {
    address: SocketAddr,
    hits: Arc<Mutex<usize>>,
}

async fn stand_in(at: &str) -> StandIn {
    let listener = tokio::net::TcpListener::bind(at)
        .await
        .expect("a loopback listener");
    let address = listener.local_addr().expect("an address");
    let hits = Arc::new(Mutex::new(0));
    let counted = Arc::clone(&hits);
    tokio::spawn(async move {
        while let Ok((mut stream, _)) = listener.accept().await {
            let mut buffer = [0u8; 4096];
            let read = tokio::time::timeout(Duration::from_secs(5), stream.read(&mut buffer)).await;
            if read.is_ok() {
                *counted.lock().expect("the count is not poisoned") += 1;
            }
            let _ = stream
                .write_all(b"HTTP/1.1 200 OK\r\ncontent-length: 2\r\nconnection: close\r\n\r\n{}")
                .await;
        }
    });

    StandIn { address, hits }
}

impl StandIn {
    fn hits(&self) -> usize {
        *self.hits.lock().expect("the count is not poisoned")
    }
}

fn request(url: String) -> HttpRequest {
    HttpRequest {
        url,
        headers: vec![(
            "authorization".to_owned(),
            "Bearer synthetic-access-token".to_owned(),
        )],
        body: Vec::new(),
    }
}

/// Starts this test's binary again with a proxy named for every address, and nothing kept from it.
#[test]
fn a_request_to_a_loopback_address_never_goes_through_a_proxy() {
    // The port of the child's proxy stand-in: taken here, and bound again there.
    let held = TcpListener::bind("127.0.0.1:0").expect("a loopback listener");
    let proxy = held.local_addr().expect("an address");
    drop(held);

    let Output {
        status,
        stdout,
        stderr,
    } = Command::new(std::env::current_exe().expect("this test's binary"))
        .args(["--exact", "the_probe", "--nocapture"])
        .env("FCM_PROXY_PROBE", proxy.port().to_string())
        .env("HTTP_PROXY", format!("http://{proxy}"))
        .env("http_proxy", format!("http://{proxy}"))
        .env("NO_PROXY", "")
        .env("no_proxy", "")
        .env_remove("ALL_PROXY")
        .env_remove("all_proxy")
        .output()
        .expect("the child runs");

    assert!(
        status.success(),
        "the probe failed\n{}\n{}",
        String::from_utf8_lossy(&stdout),
        String::from_utf8_lossy(&stderr)
    );
}

/// Runs only in the child process the test above starts: it does nothing without the port it is given.
#[tokio::test]
async fn the_probe() {
    let Ok(port) = std::env::var("FCM_PROXY_PROBE") else {
        return;
    };
    let proxy = stand_in(&format!("127.0.0.1:{port}")).await;
    let local = stand_in("127.0.0.1:0").await;
    let server = Server::start(Vec::new()).await;
    let application = app(&server, &[]);

    application
        .scope(async || {
            let config = laravel::config();
            let section = config.section::<FcmConfig>();
            // Google's token endpoint, and FCM's API on loopback: with a proxy named by the
            // environment, a request in clear to the loopback address would carry the token to it.
            let endpoints = Endpoints::new()
                .with_fcm(format!("http://{}/v1/", local.address))
                .expect("FCM's API on loopback")
                .with_token(laravel_rust_fcm_core::TOKEN_ENDPOINT)
                .expect("Google's token endpoint");
            let transport = FcmTransport::new(section, &endpoints).expect("a transport");

            let reply = transport
                .send(request(format!(
                    "http://{}/v1/projects/synthetic/messages:send",
                    local.address
                )))
                .await
                .expect("the local server answered");
            assert_eq!(reply.status, 200);
            assert_eq!(local.hits(), 1, "the local server got the request itself");
            assert_eq!(proxy.hits(), 0, "nothing went through the proxy");

            // Any other address keeps the proxies the environment names.
            let away = transport
                .send(request("http://192.0.2.1:9/v1/".to_owned()))
                .await
                .expect("the proxy answers for it");
            assert_eq!(away.status, 200);
            assert_eq!(proxy.hits(), 1, "it was asked for through the proxy");

            // Without an endpoint on loopback there is no client without a proxy, and a request to a
            // loopback address is not made at all.
            let plain = FcmTransport::new(section, &Endpoints::new()).expect("a transport");
            let refused = plain
                .send(request(format!("http://{}/v1/", local.address)))
                .await
                .expect_err("refused");
            assert!(matches!(refused, TransportError::Connect(_)), "{refused}");
            assert_eq!(local.hits(), 1);
            assert_eq!(proxy.hits(), 1);
        })
        .await;
}
