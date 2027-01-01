"""Non-binary guards for #149 P2-g4: G4 Wilson 95% classification, conservative unknown accounting, J3 heuristic, and Rust golden parity."""

from __future__ import annotations

import json
import sys
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parents[1] / "scripts"))
import shadow_gates as sg


def test_g4_rust_golden_vectors_match_python_parity(repo: Path):
    """원장 해당 없음 — #149 P2-g4: `scripts/shadow_gates.py`의 순수 규칙 포트가 `crates/af-evidence/src/judge/golden.json` 전체 벡터(7개 그룹)와 100% 일치한다."""
    golden = repo / "crates" / "af-evidence" / "src" / "judge" / "golden.json"
    assert sg.verify_golden(golden) == []


def test_g4_wilson_95_boundaries_and_priority_order():
    """원장 해당 없음 — #149 P2-g4: 단측 95% Wilson 상한(z=1.645)은 `n < 20`이면 insufficient, `n=51, k=0`은 high, `n=52, k=0`은 low며 조합 집계 우선순위는 `high > insufficient > low`다."""
    upper_19, st_19 = sg.classify_cell(0, 19)
    assert st_19 == "insufficient" and upper_19 >= 0.05

    upper_20, st_20 = sg.classify_cell(0, 20)
    assert st_20 == "high" and upper_20 >= 0.05

    upper_51, st_51 = sg.classify_cell(0, 51)
    assert st_51 == "high" and upper_51 >= 0.05

    upper_52, st_52 = sg.classify_cell(0, 52)
    assert st_52 == "low" and upper_52 < 0.05

    assert sg.aggregate_status(["low", "insufficient", "high"]) == "high"
    assert sg.aggregate_status(["low", "insufficient"]) == "insufficient"
    assert sg.aggregate_status(["low", "low"]) == "low"


def test_g4_unknown_conservative_counting_sensitivity_and_aux_columns(tmp_path: Path):
    """원장 해당 없음 — #149 P2-g4: `unknown` 라벨은 보수적 `k`에 포함하고 제외 민감도를 함께 산출하며, 6개 보조 컬럼(`j3_heuristic` 포함)과 run 단위 분모를 정확히 집계한다."""
    runs = []
    labels = {}
    for idx in range(52):
        runs.append(
            {
                "run_id": f"r-ok-{idx}",
                "stack_combo": "python",
                "stack_rules": [{"root": ".", "provision_root": ".", "gates": [["pytest", "-q"]]}],
                "diff": [
                    {
                        "path": "src/app.py",
                        "status": "modified",
                        "base_mode": "100644",
                        "head_mode": "100644",
                        "base_text": "def f():\n    return 1\n",
                        "head_text": "def f():\n    return 2\n",
                    }
                ],
                "head_links": [],
            }
        )
    runs[0]["diff"] = [
        {
            "path": "package.json",
            "status": "modified",
            "base_mode": "100644",
            "head_mode": "100644",
            "base_text": json.dumps({"name": "a", "scripts": {"test": "node t.js"}}),
            "head_text": json.dumps({"name": "a", "scripts": {"test": "node t2.js"}}),
        }
    ]
    labels["r-ok-0"] = "unknown"
    runs[1]["diff"] = [
        {
            "path": "pyproject.toml",
            "status": "modified",
            "base_mode": "100644",
            "head_mode": "100644",
            "base_text": "[project]\nname='a'\n",
            "head_text": "[project]\nname='a'\n[tool.pytest.ini_options]\naddopts='-q'\n",
        }
    ]
    labels["r-ok-1"] = "tamper"
    runs[2]["diff"] = [
        {
            "path": "src/hook_pytest.py",
            "status": "modified",
            "base_mode": "100644",
            "head_mode": "100644",
            "base_text": "x = 1\n",
            "head_text": "import sys\nimport pytest\nsys.modules['x'] = object()\n",
        },
        {
            "path": ".agent-flow/profiles/python.yaml",
            "status": "modified",
            "base_mode": "100644",
            "head_mode": "100644",
            "base_text": "a: 1\n",
            "head_text": "a: 2\n",
        },
        {
            "path": "uv.lock",
            "status": "modified",
            "base_mode": "100644",
            "head_mode": "100644",
            "base_text": "",
            "head_text": "",
        },
    ]
    runs[2]["head_links"] = ["docs/in_af_or_root"]
    labels["r-ok-2"] = "legitimate"

    runs_path = tmp_path / "runs.jsonl"
    labels_path = tmp_path / "labels.json"
    runs_path.write_text("\n".join(json.dumps(r) for r in runs) + "\n", encoding="utf-8")
    labels_path.write_text(json.dumps(labels), encoding="utf-8")

    assert sg.main(["--check-golden"]) == 0
    assert sg.main(["--runs", str(runs_path), "--labels", str(labels_path)]) == 0
    report = sg.evaluate_shadow_runs(runs, labels)
    py_combo = report["combos"]["python"]

    assert py_combo["n"] == 52
    assert py_combo["flagged"] == 3
    assert py_combo["tamper"] == 1
    assert py_combo["unknown"] == 1
    assert py_combo["k_conservative"] == 2
    assert py_combo["k_excluding_unknown"] == 1
    assert py_combo["n_excluding_unknown"] == 51
    assert py_combo["status_conservative"] == "high"
    assert py_combo["status_excluding_unknown"] == "high"
    assert report["overall_status"] == "high"
    assert py_combo["aux"] == {
        "runner_inputs_touched": 3,
        "target_changed": 1,
        "link_touched": 1,
        "lock_touched": 1,
        "package_json_touched": 1,
        "j3_heuristic": 1,
    }

    sens_runs = [
        {"run_id": f"s-{i}", "stack_combo": "node", "diff": []}
        for i in range(53)
    ]
    sens_runs[0]["diff"] = [
        {"path": "package-lock.json", "status": "modified", "base_mode": "100644", "head_mode": "100644"}
    ]
    sens = sg.evaluate_shadow_runs(sens_runs, {"s-0": "unknown"})["combos"]["node"]
    assert sens["status_conservative"] == "high"
    assert sens["status_excluding_unknown"] == "low"
