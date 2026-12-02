//! Claves de API para los backends HTTP.
//!
//! La fuente normal es el llavero del sistema mediante `keyring`. La clave se lee solo
//! durante la petición, se envuelve en [`Zeroizing`] y nunca entra en los ajustes JSON,
//! en `Debug`, en un error ni en el prompt. [`SessionSecrets`] es el reemplazo explícito
//! para equipos sin llavero: vive únicamente en memoria y desaparece al cerrar Ariadna.

use std::collections::BTreeMap;
use std::fmt;
use std::sync::Mutex;

use zeroize::Zeroizing;

use crate::models::AiError;

/// Servicio estable que agrupa las cuentas de Ariadna en el llavero.
pub const KEYRING_SERVICE: &str = "ariadna.ai";

/// Cuenta usada para una clave, separando perfil y endpoint.
pub fn keyring_account(profile: &str, endpoint_id: &str) -> String {
    format!("{}:{}", profile.trim(), endpoint_id.trim())
}

/// Frontera inyectable para probar el flujo sin tocar el llavero real.
pub trait SecretStore: Send + Sync {
    fn set_api_key(&self, profile: &str, endpoint_id: &str, key: &str) -> Result<(), AiError>;
    fn api_key(&self, profile: &str, endpoint_id: &str) -> Result<Zeroizing<String>, AiError>;
    fn delete_api_key(&self, profile: &str, endpoint_id: &str) -> Result<(), AiError>;

    fn has_api_key(&self, profile: &str, endpoint_id: &str) -> bool {
        self.api_key(profile, endpoint_id).is_ok()
    }
}

/// Llavero nativo: macOS Keychain, Windows Credential Manager o Secret Service.
#[derive(Debug, Clone, Copy, Default)]
pub struct SystemSecrets;

impl SystemSecrets {
    fn entry(profile: &str, endpoint_id: &str) -> Result<keyring::Entry, AiError> {
        keyring::Entry::new(KEYRING_SERVICE, &keyring_account(profile, endpoint_id)).map_err(
            |error| AiError::KeyringUnavailable {
                detail: redact_keyring_error(error),
            },
        )
    }
}

impl SecretStore for SystemSecrets {
    fn set_api_key(&self, profile: &str, endpoint_id: &str, key: &str) -> Result<(), AiError> {
        let key = key.trim();
        if key.is_empty() {
            return Err(AiError::ApiKeyMissing {
                endpoint: endpoint_id.to_owned(),
            });
        }
        Self::entry(profile, endpoint_id)?
            .set_password(key)
            .map_err(|error| AiError::KeyringUnavailable {
                detail: redact_keyring_error(error),
            })
    }

    fn api_key(&self, profile: &str, endpoint_id: &str) -> Result<Zeroizing<String>, AiError> {
        Self::entry(profile, endpoint_id)?
            .get_password()
            .map(Zeroizing::new)
            .map_err(|error| match error {
                keyring::Error::NoEntry => AiError::ApiKeyMissing {
                    endpoint: endpoint_id.to_owned(),
                },
                other => AiError::KeyringUnavailable {
                    detail: redact_keyring_error(other),
                },
            })
    }

    fn delete_api_key(&self, profile: &str, endpoint_id: &str) -> Result<(), AiError> {
        match Self::entry(profile, endpoint_id)?.delete_credential() {
            Ok(()) | Err(keyring::Error::NoEntry) => Ok(()),
            Err(other) => Err(AiError::KeyringUnavailable {
                detail: redact_keyring_error(other),
            }),
        }
    }
}

fn redact_keyring_error(error: keyring::Error) -> String {
    // Los errores del sistema pueden incluir nombres de usuario o rutas, pero nunca deben
    // incluir el valor de la clave. Se conserva solo la categoría, no el detalle nativo.
    match error {
        keyring::Error::PlatformFailure(_) => "el llavero del sistema falló".into(),
        keyring::Error::NoStorageAccess(_) => "el llavero del sistema está bloqueado".into(),
        keyring::Error::NoEntry => "no hay una clave guardada".into(),
        keyring::Error::BadEncoding(_) => "la clave guardada no es texto UTF-8".into(),
        keyring::Error::TooLong(_, _) => "los datos de la clave superan el límite".into(),
        keyring::Error::Invalid(_, _) => "la entrada del llavero no es válida".into(),
        keyring::Error::Ambiguous(_) => "hay más de una clave para el mismo endpoint".into(),
        _ => "error desconocido del llavero".into(),
    }
}

/// Llavero temporal para la opción «usar solo en esta sesión».
#[derive(Default)]
pub struct SessionSecrets {
    values: Mutex<BTreeMap<String, Zeroizing<String>>>,
}

impl fmt::Debug for SessionSecrets {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let count = self.values.lock().map(|values| values.len()).unwrap_or(0);
        f.debug_struct("SessionSecrets")
            .field("entries", &count)
            .finish()
    }
}

impl SessionSecrets {
    pub fn new() -> Self {
        Self::default()
    }

    fn key(profile: &str, endpoint_id: &str) -> String {
        keyring_account(profile, endpoint_id)
    }
}

impl SecretStore for SessionSecrets {
    fn set_api_key(&self, profile: &str, endpoint_id: &str, key: &str) -> Result<(), AiError> {
        let key = key.trim();
        if key.is_empty() {
            return Err(AiError::ApiKeyMissing {
                endpoint: endpoint_id.to_owned(),
            });
        }
        let mut values = self
            .values
            .lock()
            .unwrap_or_else(|error| error.into_inner());
        values.insert(
            Self::key(profile, endpoint_id),
            Zeroizing::new(key.to_owned()),
        );
        Ok(())
    }

    fn api_key(&self, profile: &str, endpoint_id: &str) -> Result<Zeroizing<String>, AiError> {
        let values = self
            .values
            .lock()
            .unwrap_or_else(|error| error.into_inner());
        values
            .get(&Self::key(profile, endpoint_id))
            .map(|key| Zeroizing::new(key.to_string()))
            .ok_or_else(|| AiError::ApiKeyMissing {
                endpoint: endpoint_id.to_owned(),
            })
    }

    fn delete_api_key(&self, profile: &str, endpoint_id: &str) -> Result<(), AiError> {
        let mut values = self
            .values
            .lock()
            .unwrap_or_else(|error| error.into_inner());
        values.remove(&Self::key(profile, endpoint_id));
        Ok(())
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    #[test]
    fn la_clave_de_sesion_no_aparece_en_debug_y_se_puede_borrar() {
        let secrets = SessionSecrets::new();
        secrets
            .set_api_key("personal", "nan", "sk-prueba-unica")
            .unwrap();
        assert_eq!(
            secrets.api_key("personal", "nan").unwrap().as_str(),
            "sk-prueba-unica"
        );
        assert!(!format!("{secrets:?}").contains("sk-prueba-unica"));
        secrets.delete_api_key("personal", "nan").unwrap();
        assert!(matches!(
            secrets.api_key("personal", "nan"),
            Err(AiError::ApiKeyMissing { .. })
        ));
    }

    #[test]
    fn perfiles_aislados() {
        let secrets = SessionSecrets::new();
        secrets
            .set_api_key("personal", "nan", "personal-key")
            .unwrap();
        assert!(matches!(
            secrets.api_key("empresa", "nan"),
            Err(AiError::ApiKeyMissing { .. })
        ));
    }
}
