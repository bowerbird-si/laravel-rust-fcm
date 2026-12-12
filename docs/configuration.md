# Configuration

The `fcm` section holds the key, the other senders and the settings of the request. Most of it is read from the environment, and an application changes any field in `src/app.rs`.

## Settings

| Variable | Field | What | Default |
| --- | --- | --- | --- |
| `FCM_CREDENTIALS` | `credentials` | The service-account key: the path of the JSON file Google gives, or the JSON itself. | none |
| `FCM_SENDERS` | `senders_setting` | Other senders a message picks by name, as `name=path`, separated by commas: a path to a key file, and a name used once. | none |
| `FCM_ENDPOINT` | `endpoint` | Where the messages are posted. | `https://fcm.googleapis.com/v1/` |
| `FCM_TOKEN_ENDPOINT` | `token_endpoint` | Where the access token is asked for. | `https://oauth2.googleapis.com/token` |
| `FCM_TIMEOUT` | `timeout` | How long one request may take, connection and reply, in seconds. | `30` |
| `FCM_CONNECT_TIMEOUT` | `connect_timeout` | How long connecting may take, in seconds. | `10` |

## The key

`FCM_CREDENTIALS` is the path of the key file, or the JSON of the key itself. A path is read when the sender is made, which is once, when the application boots.

The key has to be a service-account key: its `type` has to be `service_account`, and it needs `project_id`, `client_email` and `private_key`. The project id is checked against Google's rule before it is put in a URL: six to thirty lowercase letters, digits and hyphens, starting with a letter. A key that is not one stops the application in production, with a message that names the field and never holds a value of the key.

The package keeps the `private_key` field out of logs, `Debug` and errors. The service account shows `client_email` in `Debug`, and the assertion carries `client_email` and the optional `private_key_id`. Given as a path, the file is read once and its text is not kept; given as JSON, it stays in the configuration for the life of the process, so prefer the path. `Debug` of the section shows what each setting names and nothing of what it holds: `Credentials::File([not shown])` or `Credentials::Json([not shown])`, whichever was given, the names of the senders, and for each endpoint whether it is Google's. A path is not shown either, because what was given where a path belongs may be a key. See [Security](security.md).

## Other senders

An application with several Firebase projects gives each a name. In the environment:

```dotenv
FCM_SENDERS=europe=/etc/laravel/europe-service-account.json,staging=/etc/laravel/staging-service-account.json
```

The value is split on commas, so an entry names a file and never the JSON of a key. A sender whose key is given in code is added to the section, in `src/app.rs`:

An entry needs a name and a path, and a name is used once: the application does not start otherwise.

```rust
use laravel::Application;
use laravel_rust_fcm::{Credentials, FcmConfig};

let _builder = Application::configure().with_config(|config, _env| {
    config
        .section_mut::<FcmConfig>()
        .sender("coded", Credentials::file("/etc/laravel/coded-service-account.json"));
});
```

A message picks a sender with `FcmMessage::using_client("europe")`; see [Pick another sender](cookbook.md#pick-another-sender). A message that names no sender goes through the default one.

## Endpoints

Both addresses default to Google's. Another address has to be `https`, or `http` on a loopback address written as an address, such as `http://127.0.0.1:8080`. The client sends the bearer token to the FCM endpoint and posts the signed assertion to the token endpoint. For `http`, it requires a numeric loopback address because a hostname depends on system resolution. An address with a user and a password, a query or a fragment is refused too.

A local server on loopback is how the package's own tests stand in for FCM:

```rust
use laravel_rust_fcm::FcmConfig;

fn local(section: &mut FcmConfig, origin: &str) {
    section.endpoint = format!("{origin}/v1/");
    section.token_endpoint = format!("{origin}/token");
}
```

The value of `FCM_ENDPOINT` keeps its path and gets a last `/` when it has none. The request goes to `{endpoint}projects/{project}/messages:send`.

Requests to either endpoint bypass environment proxies only for `http` on a numeric loopback address. These requests carry the bearer token or assertion in cleartext. HTTPS requests, including those to loopback, use the configured proxies.

## Timeouts

`FCM_TIMEOUT` bounds one request, connecting and reading the reply. `FCM_CONNECT_TIMEOUT` bounds the connection alone. Both have to be above zero. A request that runs out of time is reported as a failure of its token, with the kind `ApiConnectionFailed`.

## Errors

| When | What happens |
| --- | --- |
| Production, no key, or a key that is not a service-account key | The application does not boot. The message names the setting. |
| Any environment, an endpoint or a timeout that is wrong, or a `FCM_SENDERS` entry that is not `name=path` | The application does not boot. |
| Another environment, no key | The application boots. A send fails with `FCM_CREDENTIALS is not set`. |
| A message names a sender that was never given | The send fails with `no FCM sender is named …`. |

## Change a setting in code

Every field is public. An application's configuration runs after the providers', so it has the last word:

```rust
use laravel::Application;
use laravel_rust_fcm::FcmConfig;

let _builder = Application::configure().with_config(|config, _env| {
    config.section_mut::<FcmConfig>().timeout = std::time::Duration::from_secs(2).into();
});
```

## Next

- [Troubleshooting](troubleshooting.md): a setting that does not take, a send that fails.
- [Testing](testing.md): a fake that needs no key.
