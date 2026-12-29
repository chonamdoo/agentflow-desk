use std::fs;
use std::path::Path;
use std::process::Command;

use af_adr_lint::rules::{
    DS_GUARD_DISABLE_ENV, DS_PART_MOUNTED_RULE, DS_SHARED_PARTS_LIST, DS_SHARED_PARTS_MANIFEST,
    DS_SHARED_PARTS_RULE,
};

pub fn write_shared_parts_fixture(root: &Path) {
    write_file(
        root,
        DS_SHARED_PARTS_MANIFEST,
        concat!(
            "{\n",
            "  \"schema\": \"agentflow.design.shared-parts.v1\",\n",
            "  \"parts\": [\n",
            "    {\n",
            "      \"id\": \"brand_logo\",\n",
            "      \"label\": \"Brand Logo\",\n",
            "      \"forbidden_suffixes\": [\"BrandLogo\"],\n",
            "      \"platforms\": {\n",
            "        \"web\": {\n",
            "          \"canonical_path\": \"app/apps/web/src/components/ui/brand-logo.tsx\",\n",
            "          \"symbol\": \"BrandLogo\",\n",
            "          \"search_roots\": [\"app/apps/web/src\"],\n",
            "          \"exclude_prefixes\": [\"app/apps/web/src/components/ui/brand-logo.tsx\"]\n",
            "        }\n",
            "      }\n",
            "    }\n",
            "  ]\n",
            "}\n",
        ),
    );
    write_file(root, DS_SHARED_PARTS_LIST, "");
    write_file(
        root,
        "app/apps/web/src/components/ui/brand-logo.tsx",
        "export function BrandLogo() { return null; }\n",
    );
    write_file(
        root,
        "app/apps/web/src/components/shell/header.tsx",
        concat!(
            "import { BrandLogo } from \"../ui/brand-logo\";\n",
            "export const Header = () => <BrandLogo />;\n",
        ),
    );
}

pub fn clear_ds_guard_disable_envs(cmd: &mut Command) -> &mut Command {
    cmd.env_remove(DS_GUARD_DISABLE_ENV)
        .env_remove("AFDESK_B_OFF")
        .env_remove("AF_B_OFF")
}

pub fn assert_no_ds_violations(stderr: &str) {
    assert!(
        !stderr.contains(DS_PART_MOUNTED_RULE) && !stderr.contains(DS_SHARED_PARTS_RULE),
        "unexpected DS guard violation in stderr:\n{stderr}"
    );
}

fn write_file(root: &Path, rel: &str, content: &str) {
    let full = root.join(rel);
    if let Some(parent) = full.parent() {
        fs::create_dir_all(parent).expect("create parent dirs");
    }
    fs::write(full, content).expect("write temp file");
}
