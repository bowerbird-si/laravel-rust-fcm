//! The configuration and the service provider: what happens before and around a send.

// Test code: it may unwrap.
#![allow(clippy::expect_used, clippy::unwrap_used)]
// An application is not `Debug`, so a start that has to fail is read with `err()`.
#![allow(clippy::err_expect)]
#![allow(
    dead_code,
    reason = "each test file shares one support module and uses part of it"
)]

mod support;

use laravel_rust_fcm::{Credentials, Fcm, FcmConfig, FcmMessage, testing};
use support::{Server, app, app_without_server, builder, credentials_file, taken};

/// A value that is not a service-account key, with something in it that must never be shown.
const NOT_A_KEY: &str = r#"{"type": "authorized_user", "private_key": "SYNTHETIC-KEY-MATERIAL"}"#;

/// Without credentials the application starts outside production, and a send says why it cannot.
#[tokio::test]
async fn without_credentials_the_application_starts_outside_production() {
    let application = app_without_server(&[]);
    application
        .scope(async || {
            let fcm = (*laravel::resolve::<Fcm>().await.expect("the service")).clone();
            let why = "FCM_CREDENTIALS is not set".to_owned();
            assert_eq!(fcm.config_error().map(ToString::to_string), Some(why.clone()));
            assert_eq!(fcm.check(false), Ok(()));
            assert_eq!(
                fcm.check(true).err().map(|error| error.to_string()),
                Some(why.clone())
            );

            let error = fcm
                .send(&FcmMessage::new().token("a-device-token"))
                .await
                .expect_err("no sender");
            assert!(error.to_string().contains(&why), "{error}");
        })
        .await;
}

/// In production the application does not boot without credentials, or with a key that is not one.
#[tokio::test]
async fn in_production_the_application_does_not_boot_without_a_key() {
    let no_key = builder()
        .with_envs([("APP_ENV", "production")])
        .try_create()
        .expect("it is built");
    let no_key = no_key.boot().await.expect_err("it does not boot");
    assert!(
        no_key.to_string().contains("FCM_CREDENTIALS is not set"),
        "{no_key}"
    );

    let bad_key = builder()
        .with_envs([("APP_ENV", "production"), ("FCM_CREDENTIALS", NOT_A_KEY)])
        .try_create()
        .expect("it is built");
    let bad_key = bad_key.boot().await.expect_err("it does not boot");
    let shown = bad_key.to_string();
    assert!(shown.contains("its `type` is not `service_account`"), "{shown}");
    assert!(!shown.contains("SYNTHETIC-KEY-MATERIAL"), "{shown}");

    // With a key, it boots.
    let key = credentials_file("synthetic-project-123");
    builder()
        .with_envs([
            ("APP_ENV", "production"),
            ("FCM_CREDENTIALS", &key.to_string_lossy()),
        ])
        .try_create()
        .expect("it is built")
        .boot()
        .await
        .expect("it boots");
}

/// A setting that is wrong stops the application in every environment.
#[tokio::test]
async fn a_setting_that_is_wrong_stops_the_application() {
    for (variable, value, said) in [
        ("FCM_ENDPOINT", "http://fcm.googleapis.com/v1/", "FCM_ENDPOINT"),
        (
            "FCM_TOKEN_ENDPOINT",
            "http://localhost:8080/token",
            "FCM_TOKEN_ENDPOINT",
        ),
        ("FCM_TIMEOUT", "0", "above zero"),
        ("FCM_SENDERS", "europe", "FCM_SENDERS"),
    ] {
        let application = builder()
            .with_envs([(variable, value)])
            .try_create()
            .expect("it is built");
        let error = application.boot().await.expect_err("it does not boot");
        assert!(error.to_string().contains(said), "{variable}={value}: {error}");
    }
}

/// The connect timeout uses seconds from its own environment variable.
#[tokio::test]
async fn connect_timeout_is_read_in_seconds() {
    let application = app_without_server(&[("FCM_CONNECT_TIMEOUT", "7"), ("FCM_TIMEOUT", "21")]);
    application
        .scope(async || {
            let config = laravel::config();
            let config = config.section::<FcmConfig>();
            let connect: laravel::time::ExactDuration = std::time::Duration::from_secs(7).into();
            let request: laravel::time::ExactDuration = std::time::Duration::from_secs(21).into();
            assert_eq!(config.connect_timeout, connect);
            assert_eq!(config.timeout, request);
        })
        .await;
}

/// The key is never shown: not by `Debug`, not in an error, not in the service.
#[tokio::test]
async fn the_key_is_never_shown() {
    let application = app_without_server(&[("FCM_CREDENTIALS", NOT_A_KEY)]);
    application
        .scope(async || {
            let shown = format!("{:?}", *laravel::config().section::<FcmConfig>());
            assert!(shown.contains("Credentials::Json([not shown])"), "{shown}");
            assert!(!shown.contains("SYNTHETIC-KEY-MATERIAL"), "{shown}");

            let fcm = (*laravel::resolve::<Fcm>().await.expect("the service")).clone();
            let error = fcm.config_error().expect("not a service account").to_string();
            assert!(error.contains("its `type` is not `service_account`"), "{error}");
            assert!(!error.contains("SYNTHETIC-KEY-MATERIAL"), "{error}");
            assert!(
                !format!("{fcm:?}").contains("SYNTHETIC-KEY-MATERIAL"),
                "the service"
            );
            assert_eq!(fcm.client(None).err().map(|error| error.to_string()), Some(error));
        })
        .await;
}

/// A sender's key file that cannot be read is not repeated in the error: what was given where a path
/// belongs may be a key.
#[tokio::test]
async fn a_key_that_cannot_be_read_is_not_repeated() {
    let application = app_without_server(&[("FCM_SENDERS", "europe=SYNTHETIC-NOT-A-PATH-KEY")]);
    application
        .scope(async || {
            let fcm = (*laravel::resolve::<Fcm>().await.expect("the service")).clone();
            let error = match fcm.client(Some("europe")) {
                Err(error) => error.to_string(),
                Ok(_) => panic!("the sender cannot be made"),
            };

            assert_eq!(error, "the credentials file could not be read");
            assert!(!format!("{fcm:?}").contains("SYNTHETIC-NOT"), "{fcm:?}");
        })
        .await;
}

/// A key given as a file is read from the file: the one way most applications give it.
#[tokio::test]
async fn a_key_given_as_a_file_is_read_from_the_file() {
    let key = credentials_file("synthetic-project-123");
    let application = app_without_server(&[("FCM_CREDENTIALS", &key.to_string_lossy())]);
    application
        .scope(async || {
            let fcm = (*laravel::resolve::<Fcm>().await.expect("the service")).clone();
            assert!(fcm.config_error().is_none());
            assert_eq!(
                fcm.client(None).expect("a sender").project_id(),
                "synthetic-project-123"
            );
        })
        .await;
}

/// One access token is asked for, and kept while it lasts: one token request for every send.
#[tokio::test]
async fn one_token_is_asked_for_and_kept_while_it_lasts() {
    let server = Server::start(vec![taken()]).await;
    let application = app(&server, &[]);
    application
        .scope(async || {
            let fcm = (*laravel::resolve::<Fcm>().await.expect("the service")).clone();
            for _ in 0..3 {
                fcm.send(&FcmMessage::new().token("token")).await.expect("sent");
            }
            let report = fcm
                .send_multicast(&FcmMessage::new(), ["a", "b"])
                .await
                .expect("sent");
            assert_eq!(report.valid_tokens(), ["a", "b"]);
        })
        .await;

    assert_eq!(server.fcm_requests().len(), 5);
    assert_eq!(server.token_requests().len(), 1, "the token is reused");
}

/// A message names a sender that was not configured.
#[tokio::test]
async fn a_sender_that_is_not_configured_is_named_in_the_error() {
    let application = app_without_server(&[]);
    application
        .scope(async || {
            let fcm = (*laravel::resolve::<Fcm>().await.expect("the service")).clone();
            let error = fcm
                .send(&FcmMessage::new().using_client("europe"))
                .await
                .expect_err("no such sender");
            assert!(
                error.to_string().contains("no FCM sender is named `europe`"),
                "{error}"
            );
        })
        .await;
}

/// The fake refuses outside the testing environment.
#[tokio::test]
async fn the_fake_refuses_outside_the_testing_environment() {
    let key = credentials_file("synthetic-project-123");
    for environment in ["production", "prod", "local"] {
        let application = builder()
            .with_envs([
                ("APP_ENV", environment),
                ("FCM_CREDENTIALS", &key.to_string_lossy()),
            ])
            .create();
        application
            .scope(async || {
                let error = testing::fake().await.expect_err("it refuses");
                assert!(
                    error.to_string().contains("APP_ENV=testing"),
                    "{environment}: {error}"
                );
            })
            .await;
    }
}

/// A sender added in code, and one named in `FCM_SENDERS`: a message picks either by name.
#[tokio::test]
async fn a_message_picks_a_named_sender() {
    let server = Server::start(vec![taken()]).await;
    let europe = credentials_file("europe-synthetic-project");
    let application = support::app_configured(
        &server,
        &[("FCM_SENDERS", &format!("named={}", europe.display()))],
        |config| {
            config.sender(
                "coded",
                Credentials::file(credentials_file("coded-synthetic-project")),
            );
        },
    );
    application
        .scope(async || {
            let fcm = (*laravel::resolve::<Fcm>().await.expect("the service")).clone();
            for (name, project) in [
                ("named", "europe-synthetic-project"),
                ("coded", "coded-synthetic-project"),
            ] {
                let client = fcm.client(Some(name)).expect("the sender");
                assert_eq!(client.project_id(), project);
            }
        })
        .await;
}
