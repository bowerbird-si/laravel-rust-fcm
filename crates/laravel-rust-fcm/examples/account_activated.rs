//! An application that tells a user the account is activated, by push notification.
//!
//! CI builds this program, and `tests/cookbook.rs` runs its notification and its listener against a
//! local server where FCM is.

use laravel::event::{Event, listener};
use laravel::notification;
use laravel_rust_fcm::{
    DeviceTokens, FcmChannel, FcmMessage, FcmServiceProvider, Notification as FcmNotification,
    NotificationFailed, Receives,
};

/// A user of the application, with the token of the app on their device.
pub struct User {
    /// The user's id, which the notification's data carries.
    pub id: i64,
    /// The token of the app on the user's device.
    pub fcm_token: String,
}

/// The user receives push notifications on their device.
impl Receives<FcmChannel> for User {
    fn route(&self) -> Option<DeviceTokens> {
        Some(DeviceTokens::one(self.fcm_token.clone()))
    }
}

/// The event of the account being activated.
pub struct AccountActivated;

#[notification]
impl AccountActivated {
    /// The push notification: what the device shows, and the data the app reads.
    #[via(FcmChannel)]
    fn fcm(&self, user: &User) -> FcmMessage {
        FcmMessage::new()
            .notification(
                FcmNotification::new()
                    .title("Account Activated")
                    .body("Your account has been activated."),
            )
            .data([("user_id", user.id.to_string())])
    }
}

/// Forgets a device token FCM does not know any more, as the PHP README's listener does.
///
/// The event says which token, and whether FCM said it is not registered any more. It does not say
/// which user: a device is found by its token.
#[listener]
pub async fn forget_expired_tokens(event: Event<NotificationFailed>) -> laravel::Result<()> {
    if let Some(token) = event.token()
        && event.is_unregistered_token()
    {
        // Delete the device that has this token.
        tracing::info!(token, "FCM does not know the device token any more");
    }

    Ok(())
}

/// Activates the account in the session, and tells the user.
async fn activate() -> laravel::Result<&'static str> {
    // The user of the session, loaded with their device token.
    let user = User {
        id: 42,
        fcm_token: "a-device-token".to_owned(),
    };

    notification::to(&user).send(AccountActivated).await?;

    Ok("Activated")
}

/// The route, in the `web` group.
pub fn routes(route: &mut laravel::routing::Router) {
    route.post("/account/activate", activate);
}

fn main() {
    let _builder = laravel::Application::configure()
        .with_providers(|providers| {
            providers.add(FcmServiceProvider::new());
        })
        .with_routing(|routing, _| {
            routing.web(routes);
        });
}
