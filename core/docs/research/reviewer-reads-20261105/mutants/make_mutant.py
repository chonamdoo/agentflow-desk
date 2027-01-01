"""Apply one reviewer-profile mutant (M1–M4) to a checkout of the fix.

Usage: python3 -I make_mutant.py <checkout> M1|M2|M3|M4
M1 restores `/` read, M2 inherit_env=true, M3 allows the whole review-<n>
directory (read), M4 restores /dev/shm read-write. Each edit must apply
exactly once; the script fails otherwise.
"""
import sys
from pathlib import Path

root, which = Path(sys.argv[1]), sys.argv[2]
PROFILE = root / "crates/af-sandbox/src/profile.rs"
REVIEW = root / "crates/af-cli/src/review.rs"
EDITS = {
    "M1": (PROFILE, "    profile.rules.push(run_path(&paths.checkout, Access::Read));\n",
           "    profile.rules.insert(0, system(\"/\", Access::Read));\n"
           "    profile.rules.push(run_path(&paths.checkout, Access::Read));\n"),
    "M2": (PROFILE, "        env,\n        inherit_env: false,\n", "        env,\n        inherit_env: true,\n"),
    "M3": (REVIEW, "let mut input_files = vec![prefix_file.clone(), suffix_file.clone()];",
           "let mut input_files = vec![base_dir.clone(), prefix_file.clone(), suffix_file.clone()];"),
    "M4": (PROFILE, "    profile.rules.push(run_path(&paths.checkout, Access::Read));\n",
           "    profile.rules.push(system(DEV_SHM, Access::ReadWrite));\n"
           "    profile.rules.push(run_path(&paths.checkout, Access::Read));\n"),
}
path, old, new = EDITS[which]
text = path.read_text()
assert text.count(old) == 1, (which, text.count(old))
path.write_text(text.replace(old, new))
print(which, "applied to", path.relative_to(root))
