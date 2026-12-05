//! Signed-bundle install identity overrides baked product identity for host
//! storage, preferences, Keychain services, and App Groups (LLP 1211.001 D1).

use crate::store::Prefs;
use crate::{install_id, with_bundle_install_id};
use ibex2::host::Host;
use std::cell::RefCell;

#[test]
fn signed_bundle_identity_overrides_baked_app_id_across_host_stores() {
    // Bare executables (no bundle) fall back to the baked app id.
    with_bundle_install_id(None, || {
        assert_eq!(install_id("com.owner.neutral"), "com.owner.neutral");
        assert_eq!(install_id(""), "");
    });

    // A signed app bundle overrides baked app_id while keeping empty app_id inert.
    with_bundle_install_id(Some("com.owner.joespizza"), || {
        assert_eq!(install_id("com.owner.neutral"), "com.owner.joespizza");
        assert_eq!(install_id(""), "");

        if cfg!(target_vendor = "apple") {
            assert_eq!(
                Prefs::resolve("com.owner.neutral", true),
                Prefs::Defaults("com.owner.joespizza".into())
            );
            assert_eq!(Prefs::resolve("", true), Prefs::Kv);
        }

        // App files (`app:/`) live under the signed bundle identity when HOME is set.
        if std::env::var_os("EXACT_AGENT").is_none() && std::env::var_os("HOME").is_some() {
            let (roots, _) = crate::picker::app_dirs("com.owner.neutral")
                .unwrap()
                .unwrap();
            for path in &roots {
                assert!(
                    path.components()
                        .any(|part| part.as_os_str() == "com.owner.joespizza"),
                    "expected signed bundle id in {}",
                    path.display()
                );
                assert!(
                    !path
                        .components()
                        .any(|part| part.as_os_str() == "com.owner.neutral"),
                    "baked neutral id leaked into {}",
                    path.display()
                );
            }
            assert!(crate::picker::app_dirs("").unwrap().is_none());
        }

        // Presence Keychain service and teardown use the signed bundle identity.
        let bindings = Host::new()
            .with_secret_store(Box::new(ibex2::secrets::MemoryStore::new()))
            .with_kv_store(Box::new(ibex2::kv::MemoryStore::new()))
            .endow(
                ibex2::grant::GrantSet::parse(
                    "storage.kv exact.presence\nstorage.kv exact.presence.items",
                )
                .unwrap(),
            );
        let (_, service) = crate::presence_secrets::keychain_backend(
            Some(&bindings),
            "secret.keep token biometry-any",
            "com.owner.neutral",
        )
        .unwrap();
        assert_eq!(service, "com.owner.joespizza.presence");

        bindings
            .kv
            .set("exact.presence.items", "token#1", b"")
            .unwrap();
        thread_local! {
            static DELETED: RefCell<Vec<(String, String)>> = const { RefCell::new(Vec::new()) };
        }
        fn record_delete(service: &str, account: &str) -> bool {
            DELETED.with(|d| {
                d.borrow_mut()
                    .push((service.to_owned(), account.to_owned()))
            });
            true
        }
        DELETED.with(|d| d.borrow_mut().clear());
        crate::store::DELETE_LOCKED_ITEM.with(|h| *h.borrow_mut() = Some(record_delete));
        let _ = crate::store::reconcile_presence::<false>(
            Some(&bindings),
            "secret.keep token",
            "com.owner.neutral",
        );
        crate::store::DELETE_LOCKED_ITEM.with(|h| *h.borrow_mut() = None);
        assert_eq!(
            DELETED.with(|d| d.borrow().clone()),
            vec![("com.owner.joespizza.presence".into(), "token#1".into())]
        );
    });

    // Unsafe bundle identifiers are refused by app_dirs.
    if std::env::var_os("EXACT_AGENT").is_none() {
        with_bundle_install_id(Some("../escape"), || {
            assert!(crate::picker::app_dirs("com.owner.neutral").is_err());
        });
    }
}

#[test]
fn app_group_matches_signed_bundle_or_baked_app_id() {
    const CHILD: &str = "EXACT_INSTALL_ID_GROUP_TEST";
    if std::env::var_os(CHILD).is_none() {
        let root = crate::TempDir(
            std::env::temp_dir().join(format!("exact-install-id-group-{}", std::process::id())),
        );
        std::fs::create_dir_all(&*root).unwrap();
        for group_app in ["com.owner.joespizza", "com.owner.neutral", "com.other.app"] {
            let output = std::process::Command::new(std::env::current_exe().unwrap())
                .args([
                    "--exact",
                    "install_id_tests::app_group_matches_signed_bundle_or_baked_app_id",
                ])
                .env(CHILD, group_app)
                .env("EXACT_APP_GROUP_APP", group_app)
                .env("EXACT_APP_GROUP_ROOT", &*root)
                .env_remove("EXACT_AGENT")
                .output()
                .unwrap();
            assert!(
                output.status.success(),
                "{group_app}:\n{}\n{}",
                String::from_utf8_lossy(&output.stdout),
                String::from_utf8_lossy(&output.stderr)
            );
        }
        return;
    }
    let group_app = std::env::var(CHILD).unwrap();
    with_bundle_install_id(Some("com.owner.joespizza"), || {
        let matched = crate::store::group_root("com.owner.neutral");
        if group_app == "com.other.app" {
            assert!(matched.is_none());
        } else {
            assert!(matched.is_some(), "expected match for {group_app}");
        }
        assert!(crate::store::group_root("").is_none());
    });
}
