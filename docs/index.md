# laravel-rust-fcm

Rust port of [`laravel-notification-channels/fcm`](https://github.com/laravel-notification-channels/fcm): Firebase Cloud Messaging push notifications, with a message builder and two notification channels that send through FCM HTTP v1 and report failed tokens.

A notification builds one message, and the package takes it to every device token of the notifiable, or to a topic. It makes the access token itself, keeps it while it lasts, and tells you which tokens FCM refused. The message, the requests and the failures are tested against fixtures that the PHP package and the SDK it sends through generate.

| If you want to… | Read |
| --- | --- |
| Install the package and send a first notification | [Getting started](getting-started.md) |
| Know what a message holds and what FCM receives | [Messages](messages.md) |
| Handle failed tokens, send to a topic, pick a sender, send from code | [Cookbook](cookbook.md) |
| Set the key, the senders and the endpoints | [Configuration](configuration.md) |
| Test code that sends | [Testing](testing.md) |
| Find the Rust equivalent of a PHP call | [Migrating from PHP](migrating-from-php.md) |
| Find why a notification did not arrive | [Troubleshooting](troubleshooting.md) |
| Know where the key goes and what is checked | [Security](security.md) |

Community package, not affiliated with Laravel.
