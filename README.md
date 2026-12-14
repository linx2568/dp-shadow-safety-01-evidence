# DP-SHADOW-GENERATION-SAFETY-01 evidence

Evidence bundle for the local source task **DP-SHADOW-GENERATION-SAFETY-01 +
02B Evidence Finalization**. Public only so the reviewer can read the files
without access to the development machine. Nothing here is deployed.

## Scope

| item | value |
| --- | --- |
| repository | `D:\dev\projects\deep-prediction` (local working tree) |
| HEAD | `af7eaa08c3b99247fe9927ec971bd3ed86daee04` |
| branch | `main`, ahead 34, behind 0 |
| committed / pushed | false / false (main project untouched) |
| deployed | false — no SSH, no VPS, no unit restart |
| Kill Switch | unchanged (engaged) |
| credentials | none loaded, none sent |
| build profile | `cargo test` (debug, tests run on spawned threads) |

The authorization covers local source + tests only. R-1 / R-2 change Shadow
decisions **only** in the "old generation / invalid old book" window; the
evidence-only fixes in 02B are listed separately in the report and in
`DP-SHADOW-GENERATION-SAFETY-01-MANIFEST.json` under `scope_split`.

## Measured results

| check | result |
| --- | --- |
| `cargo test -p deep-prediction --lib -- --test-threads=1` | 818 passed / 0 failed / 7 ignored, 182.52 s |
| `cd desktop && cargo test --bin deep-prediction-desktop -- --test-threads=1` | 150 passed / 0 failed / 1 ignored, 5.28 s |
| 60-case fill parity (`DP_R2R1_COMPARISON_OUT`) | 3084 B / 61 rows, SHA256 `17BB1821F66EE7F1F62890AAC3D6A9E3048A39FF1A48918EB4EFBCCA27DD1BC4`, byte-identical to the R1 baseline |
| SAMPLE rebuild (`DP_02B_SAMPLE_OUT`) | 1926 B, SHA256 `77630AB26A78BAD9B73CBCA514E459608BDEFF4A0F2EF7CDBCFD5F664981F987`, byte-identical to the delivered file |
| schema validation (jsonschema, Draft 2020-12) | meta-valid, SAMPLE valid, v1 rejected, `required == emitted` on all five objects |

Test arithmetic: 763 + 41 − 3 = 801 (02B) → + 7 = 808 (SAFETY-01 round 1) →
+ 10 = **818** (this round). The earlier `798` line is superseded and is not
quoted as a result anywhere.

## Files

| path | bytes | SHA256 | evidence level |
| --- | --- | --- | --- |
| `DP-SHADOW-GENERATION-SAFETY-01-REPORT.md` | 26827 | `2A4FA242322126EE1331085BC623AB10D3CC9B4E30FEC45A1ECBE5AE71250116` | DELIVERABLE |
| `DP-SHADOW-GENERATION-SAFETY-01-MANIFEST.json` | 4876 | `EE1BD64F61CE9C12A25B0216CC24A80291B9B563444B09357457834F52FFC2BE` | DELIVERABLE |
| `DP-SHADOW-GENERATION-SAFETY-01-VERIFICATION.json` | 5484 | `FB119C5303BE2035B55CBBB544AD085A3C0C28EE078FD5F965E967C80315FBA9` | DELIVERABLE |
| `DP-SHADOW-EXECUTION-EVIDENCE-02B-REPORT.md` | 23564 | `70B85211D1EF543ABC91617D8E455CFFE28A37030F98DA436094054576C93A20` | DELIVERABLE |
| `DP-SHADOW-EXECUTION-EVIDENCE-02B-MANIFEST.json` | 10857 | `7AC9A0B98EBA0D0962EE2A636260B8854A44125624D33F41D9201F1F5E53923F` | DELIVERABLE |
| `DP-SHADOW-EXECUTION-EVIDENCE-02B-GENERATION-FLOW.md` | 18504 | `E0912406EA182D0A2BDBB6B43D5DAEC3E79CC990389109E0660E4454BA368757` | DELIVERABLE |
| `DP-SHADOW-EXECUTION-EVIDENCE-02B-code-delta.rs` | 57726 | `913F291549E9B06B1C807A5FCE095D91FD4D71DB1965C8CC5A5CC5B974F8AF11` | DELIVERABLE |
| `DP-SHADOW-EXECUTION-EVIDENCE-02B-data-dictionary.md` | 28114 | `EF5ED2140D2B516574FE13155B1E493A71EF8F1CC58C0DF20DCD04E3300C1BAC` | DELIVERABLE |
| `DP-SHADOW-EXECUTION-EVIDENCE-02B-schema.json` | 18771 | `71D9407C1319A773B8A28998F794E94F31718B2A806C63D8EFD8C1217EA5B6EA` | DELIVERABLE |
| `DP-SHADOW-EXECUTION-EVIDENCE-02B-SAMPLE.json` | 1926 | `77630AB26A78BAD9B73CBCA514E459608BDEFF4A0F2EF7CDBCFD5F664981F987` | DELIVERABLE |
| `evidence/core_test_serial.txt` | 65958 | `538FAD024847E1F1897D4A924BE1862C7996B71B7A4A5391ECE12A988BE45E99` | RAW_OUTPUT |
| `evidence/desktop_test_serial.txt` | 13116 | `28FFE07C1BEDC7DF4528575EE0FBF07A0A2CE310A71ABEDEEDE973E447FDFCE7` | RAW_OUTPUT |
| `evidence/schema_verify_output.txt` | 1696 | `AB0E6782420342BA298072B556F9660F643D08DDDD99D30FD9EA9217EE123883` | RAW_OUTPUT |

Evidence levels follow the project convention: `UNIT` / `MOCK` /
`UI_TEST` / `UIA_LIVE` / `SCREENSHOT` / `LIVE_VENUE`. Everything above is
`UNIT` (test assertions) or raw command output; nothing is `LIVE_VENUE`, and no
production system was touched.

## How to re-check

```powershell
# hashes
Get-FileHash -Algorithm SHA256 *.md *.json *.rs

# tests (from the repo root)
cargo test -p deep-prediction --lib -- --test-threads=1
cd desktop; cargo test --bin deep-prediction-desktop -- --test-threads=1

# 60-case parity
$env:DP_R2R1_COMPARISON_OUT = "$env:TEMP\cmp.tsv"
cargo test --lib -- --test-threads=1 r2r1_comparison_dump_is_deterministic
# then compare against docs/DP-SHADOW-EXECUTION-EVIDENCE-02A-R1-comparison.tsv
```

## Boundaries honoured

- No SSH, no VPS access, no deploy or restart of `dp-shadow`, `dp-live` untouched.
- No strategy parameter, stake, live-switch or Gate change.
- `simulate_buy_usdc_exact` and the fee / PnL / notional / shares formulas untouched.
- No DP-RESEARCH-02 preregistration change, no repo-wide `cargo fmt`,
- No user uncommitted change overwritten, nothing added / committed / pushed to
the main project.

## Retention

This is a temporary evidence repo. Delete it once the review is closed.
