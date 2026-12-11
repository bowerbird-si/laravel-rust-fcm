//! The service provider. PHP: `kreait/laravel-firebase`'s `ServiceProvider`, which binds `Messaging`.

use laravel::config::{Config, Env};
use laravel::container::{Container, Registrar};
use laravel::foundation::ServiceProvider;

use crate::{Fcm, FcmConfig};

/// Registers the `fcm` config section and the [`Fcm`] service, and checks the settings when the
/// application boots.
///
/// ```
/// use laravel::Application;
/// use laravel_rust_fcm::FcmServiceProvider;
///
/// let _builder = Application::configure().with_providers(|providers| {
///     providers.add(FcmServiceProvider::new());
/// });
/// ```
///
/// In production the application does not start without credentials, or with a setting that is
/// wrong. Elsewhere it starts: an application that sends nothing needs no key, and one that sends
/// gets the error when it does.
#[derive(Debug, Clone, Copy, Default)]
#[non_exhaustive]
pub struct FcmServiceProvider;

impl FcmServiceProvider {
    /// The provider.
    #[must_use]
    pub fn new() -> Self {
        Self
    }
}

impl ServiceProvider for FcmServiceProvider {
    fn config(&self, config: &mut Config, env: &Env) {
        config.discover(env!("CARGO_CRATE_NAME"), env);
    }

    fn register(&self, app: &mut Registrar) {
        app.singleton(|app: Container| async move {
            let config = app.config().section::<FcmConfig>().clone();

            Ok(Fcm::from_config(&config))
        });
    }

    async fn boot(&self, app: &Container) -> laravel::Result<()> {
        let production = app.config().app.env.is_production();
        let fcm = app.resolve::<Fcm>().await?;

        app.config()
            .section::<FcmConfig>()
            .validate()
            .and_then(|()| fcm.check(production))
            .map_err(|error| laravel::abort_with(500, error.to_string()))
    }
}
