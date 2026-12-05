//! Android package install identity (`EXACT_PACKAGE`) overrides baked product
//! identity for host storage, Keystore presence paths, and runner audiences
//! (LLP 1211.001 D1).

use crate::{install_id, with_package_install_id};
use exact_kernel::NodeType;
use exact_plan::{builder::PlanBuilder, Value};
use exact_runner::{DataError, DataSource};

struct Named(&'static str);

impl DataSource for Named {
    fn app_id(&self) -> &str {
        self.0
    }
    fn query(&mut self, name: &str, _: &[Value]) -> Result<Value, DataError> {
        Err(DataError::UnknownSource(name.into()))
    }
}

#[test]
fn package_identity_overrides_baked_app_id_across_painted_host_stores() {
    if !crate::own_process() {
        return;
    }

    // Without an Android package identity, baked `app_id` stands.
    with_package_install_id(None, || {
        assert_eq!(install_id("com.owner.neutral"), "com.owner.neutral");
        assert_eq!(install_id(""), "");
    });

    // With an Android package identity, storage, presence keystore, and runner
    // install identity use the package name while empty `app_id` stays inert.
    with_package_install_id(Some("com.owner.joespizza"), || {
        assert_eq!(install_id("com.owner.neutral"), "com.owner.joespizza");
        assert_eq!(install_id(""), "");

        let (roots, _) = crate::picker::app_dirs("com.owner.neutral")
            .unwrap()
            .unwrap();
        for path in &roots {
            assert!(
                path.components()
                    .any(|part| part.as_os_str() == "com.owner.joespizza"),
                "expected package id in {}",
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
        let store_root = crate::picker::store_root("com.owner.neutral")
            .unwrap()
            .unwrap();
        assert!(store_root
            .components()
            .any(|part| part.as_os_str() == "com.owner.joespizza"));
        assert!(crate::picker::app_dirs("").unwrap().is_none());

        crate::presence_secrets::on_keystore(|_, _, _| Ok("1".into()));
        let installed =
            crate::presence_secrets::backend("com.owner.neutral", "secret.keep token biometry-any")
                .unwrap();
        let keystore = installed.keystore.expect("presence keystore directory");
        assert!(
            keystore.ends_with("exact-presence/com.owner.joespizza")
                || keystore.ends_with("exact-presence\\com.owner.joespizza"),
            "unexpected presence keystore path: {keystore}"
        );

        let breadcrumb = crate::hatches::breadcrumb::directory_for("com.owner.neutral", false);
        assert!(
            breadcrumb
                .components()
                .any(|part| part.as_os_str() == "com.owner.joespizza"),
            "expected package id in breadcrumb dir {}",
            breadcrumb.display()
        );
        assert!(
            !breadcrumb
                .components()
                .any(|part| part.as_os_str() == "com.owner.neutral"),
            "baked neutral id leaked into breadcrumb dir {}",
            breadcrumb.display()
        );
        let agent_breadcrumb = crate::hatches::breadcrumb::directory_for("com.owner.neutral", true);
        assert!(
            agent_breadcrumb
                .file_name()
                .and_then(|n| n.to_str())
                .is_some_and(
                    |n| n.contains("com.owner.joespizza") && !n.contains("com.owner.neutral")
                ),
            "unexpected agent breadcrumb dir {}",
            agent_breadcrumb.display()
        );

        let mut b = PlanBuilder::new(exact_kernel::SCHEMA_DIGEST, 1);
        b.node(NodeType::View as u8, None, None, 0, &[], &[], None);
        let mut plan = b.finish().unwrap();
        plan.app_id = "com.owner.neutral".into();
        let (host, _) = crate::host::Host::boot(
            &plan.encode(),
            Named("com.owner.neutral"),
            Box::<exact_kernel::MonospaceMeasurer>::default(),
            10.0,
            10.0,
        )
        .unwrap();
        assert_eq!(host.runner().data_ref().app_id(), "com.owner.neutral");
        assert_eq!(host.runner().install_id(), "com.owner.joespizza");
    });

    for bad in ["..", "../escape", "a/b"] {
        with_package_install_id(Some(bad), || {
            assert!(
                crate::picker::app_dirs("com.owner.neutral").is_err(),
                "{bad} must be refused"
            );
        });
    }
}
