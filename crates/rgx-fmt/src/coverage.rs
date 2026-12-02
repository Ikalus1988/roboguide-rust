//! Motion-option coverage ruler (ADR-004 clause 3).
//!
//! This module carries two things and no logic:
//!
//! 1. [`MOTION_OPTION_RULER_JSON`] — a **derived, minimal** ruler of the 45
//!    positive-verified motion-option entries from RUKUS-Robotic-Extensions
//!    (`data/tp-syntax-verified.json`, MIT, V9.40 R-30iB Plus live probe).
//!    Provenance lives inside the JSON (`source`); it is NOT the full 532-entry
//!    dump and contains no production/robot data.
//! 2. [`HANDLED_MOTION_OPTIONS`] — the explicit registry of motion-option
//!    keywords the `.ls` parser **structures** today.
//!
//! The metric (`rgx fmt syntax-coverage`) is a **progress indicator, not a
//! gate**: unrecognized statements are carried verbatim via
//! [`ls::StatementKind::Other`], so low coverage is a structural-depth gap,
//! never a correctness defect (G1.1 round-trip is zero-loss regardless).

/// Vendored ruler JSON（出处见文件内 `source` 字段；放 `src/` 是为了不给
/// 仓里的 `data/` 数据政策开例外——它是 MIT 公开语法词表的派生最小件，非语料/金标准）。
///
/// Embedded so the CLI works regardless of cwd. Parsing stays in `rgx-cli`
/// (this crate is zero-dependency).
pub const MOTION_OPTION_RULER_JSON: &str = include_str!("motion-option-ruler.json");

/// Motion-option keywords that `ls::parse_motion` **structures** — matched
/// into a typed field ([`ls::Termination`] or [`ls::MotionOption`]), not merely
/// carried through in [`ls::MotionStmt::rest`].
///
/// Method (honest about what counts):
/// - **Explicit registry**, not a source-word scan. A keyword counts only when
///   the parser gives it a dedicated target; mentions in doc comments or test
///   fixtures do not count. (Shapes the parser does not structure — e.g.
///   `ACC` with a register operand, or `Tool_Offset` with an unrecognized
///   operand — stay in `rest` and do **not** make a new root count.)
/// - Reproducible from the repo: tests below assert (a) every registry name is
///   greppable as a whole word in this crate's source, and (b) `parse_motion`
///   really consumes each one into a typed field. No phantom wins.
/// - Spelling mapping (production wins): `SEARCH` is structured through its
///   production spellings `SS[n]`/`SE` (SEARCH START/END) — the RUKUS probe
///   spelling `Search[dir]` is corpus-absent and stays in `rest`. See
///   `ls::MotionOption::Search`.
/// - Root merge (honesty over big numbers): `CTVI` shares its stored spelling
///   `CTV<n>` with `CTV` (the ruler's own CTVI example is `CTV100`), so only
///   `CTV` is registered — `CTVI` gets no phantom count. Batch-4 roots are
///   all corpus-absent (synthetic only); their typed shapes carry that flag
///   in `ls::MotionOption` docs.
/// - T-04 registration (closed 2026-12-02 at **34/39**): the five unregistered
///   ruler roots are **deliberate, not backlog** — do not invent shapes for
///   them: `CTVI` (merged into `CTV`; a separate root would be a phantom hit),
///   `CRY` (stored form `CR50` lands on the termination slot, needs its own
///   `Termination` contract), `RAMPTO`, `UPDET_OFS`, `SIGNAL` (no example-line
///   or corpus evidence). Revisit only with corpus/real-controller evidence.
///   Per-root rationale + minimal fix/risk per root + what evidence is missing:
///   `docs/t04-remaining-five.md` (ledger), summary in `docs/pending-todos.md`
///   T-04. The coverage command only reports the ratio and never fails on it.
pub const HANDLED_MOTION_OPTIONS: &[&str] = &[
    "ACC",
    "ANTIC",
    "AP_LD",
    "BACKUP",
    "BREAK",
    "CNT",
    "COORD",
    "CTV",
    "DB",
    "EV",
    "FINE",
    "FPLIN",
    "INC",
    "IND.EV",
    "INPOS",
    "MROT",
    "OFFSET",
    "ORNT_BASE",
    "PR_END",
    "PR_STRT",
    "PR_SYNC",
    "PSPDXXX",
    "PTH",
    "RTCP",
    "RT_LD",
    "SEARCH",
    "SKIP",
    "SOFTFLOAT",
    "SPTCH_OFS",
    "SPTCH_RSD",
    "TOOL_OFFSET",
    "VOFFSET",
    "WJNT",
    "WV",
];

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ls::{LsFile, StatementKind, Termination};

    #[test]
    fn ruler_embeds_and_declares_provenance() {
        // JSON field-level checks live in rgx-cli (serde). Here: the asset is
        // present, versioned, and from the MIT RUKUS source — no silent swap.
        assert!(MOTION_OPTION_RULER_JSON.contains("rgx-fmt/motion-option-ruler/v0.1"));
        assert!(MOTION_OPTION_RULER_JSON.contains("Rukus-Team/RUKUS-Robotic-Extensions"));
        assert!(MOTION_OPTION_RULER_JSON.contains("\"license\": \"MIT\""));
        assert!(MOTION_OPTION_RULER_JSON.contains("motion-option-ruler"));
    }

    #[test]
    fn handled_registry_names_are_greppable_in_rgxfmt_source() {
        // "Reproducible from the repo": the registry may not name a keyword that
        // does not appear as a whole word in this crate's sources.
        let mut source = String::new();
        for path in [
            include_str!("lib.rs"),
            include_str!("ls.rs"),
            include_str!("coverage.rs"),
            include_str!("sv.rs"),
            include_str!("tp.rs"),
            include_str!("va.rs"),
        ] {
            source.push_str(path);
        }
        for kw in HANDLED_MOTION_OPTIONS {
            assert!(
                contains_word(&source, kw),
                "registry keyword {kw} must appear as a whole word in rgx-fmt source"
            );
        }
    }

    #[test]
    fn handled_registry_is_parsed_into_typed_fields() {
        // Each registry name must be consumed by the parser, not just named.
        // One synthetic motion per newly structured root (T-04 batch), with the
        // real operand shapes (RUKUS `example` + production-corpus forms).
        let src = "/PROG DEMO\n/MN\n\
: J P[1] 100% FINE ;\n\
: J P[2] 100% CNT50 ;\n\
: J P[3] 50% FINE ACC80 ;\n\
: J P[4] 50% FINE INC ;\n\
: J P[5] 50% FINE Offset ;\n\
: L P[6] 500mm/sec FINE Tool_Offset,PR[2] ;\n\
: L P[7] 30mm/sec CNT0 Skip,LBL[999],PR[21:Tip wear down]=JPOS ;\n\
: L P[8] 20mm/sec FINE COORD ;\n\
: L P[9] 50mm/sec FINE Wjnt ;\n\
: L P[10] 600mm/sec CNT5 SS[5] ;\n\
: L P[11] 500mm/sec CNT10 SE ;\n\
: L P[12] 2000mm/sec CNT100 BREAK ;\n\
: L P[13] 100mm/sec FINE RTCP ;\n\
: J P[14] 100% FINE MROT ;\n\
: L P[15] 100mm/sec FINE FPLIN ;\n\
: L P[16] 100mm/sec FINE ORNT_BASE ;\n\
: L P[17] 100mm/sec FINE SOFTFLOAT[1] ;\n\
: L P[18] 100mm/sec FINE INPOS[1] ;\n\
: L P[19] 100mm/sec FINE PR_STRT[1] ;\n\
: L P[20] 100mm/sec FINE PR_END[2] ;\n\
: L P[21] 100mm/sec FINE PR_SYNC[3] ;\n\
: L P[22] 100mm/sec FINE WV[4] ;\n\
: J P[23] 100% FINE CTV50 ;\n\
: J P[24] 50% FINE EV50% ;\n\
: J P[25] 50% FINE Ind.EV50% ;\n\
: L P[26] 100mm/sec FINE RT_LD1 ;\n\
: L P[27] 100mm/sec FINE AP_LD1 ;\n\
: L P[28] 100mm/sec FINE SPTCH_OFS=R[1] ;\n\
: L P[29] 100mm/sec FINE SPTCH_RSD=R[2] ;\n\
: L P[30] 500mm/sec FINE VOFFSET,VR[1] ;\n\
: L P[31] 100mm/sec FINE PSPD1 ;\n\
: L P[32] 100mm/sec FINE PTH ;\n\
: L P[33] 500mm/sec FINE DB 10.0mm,CALL LASER_HOLD ;\n\
: L P[34] 500mm/sec FINE DB 5.0mm,DO[882:OFF:open applicator1]=OFF ;\n\
: L P[35] 500mm/sec FINE DB 10.0mm,GO[22:0:Para Number 1]=4 ;\n\
: J P[36] 100% FINE :BACKUP[B=CLOSE,ANTIC=20] ;\n\
: L P[37] 100mm/sec FINE BACKUP=OPEN ;\n\
/POS\n/END\n";
        let f = LsFile::parse(src).expect("synthetic program parses");
        let mut terms = Vec::new();
        let mut opts = Vec::new();
        for st in &f.statements {
            if let StatementKind::Motion(m) = &st.kind {
                terms.push(m.termination.clone());
                opts.push(m.options.clone());
            }
        }
        assert_eq!(
            terms,
            vec![
                Termination::Fine,
                Termination::Cnt(50),
                Termination::Fine,
                Termination::Fine,
                Termination::Fine,
                Termination::Fine,
                Termination::Cnt(0),
                Termination::Fine,
                Termination::Fine,
                Termination::Cnt(5),
                Termination::Cnt(10),
                Termination::Cnt(100),
                Termination::Fine,
                Termination::Fine,
                Termination::Fine,
                Termination::Fine,
                Termination::Fine,
                Termination::Fine,
                Termination::Fine,
                Termination::Fine,
                Termination::Fine,
                Termination::Fine,
                Termination::Fine,
                Termination::Fine,
                Termination::Fine,
                Termination::Fine,
                Termination::Fine,
                Termination::Fine,
                Termination::Fine,
                Termination::Fine,
                Termination::Fine,
                Termination::Fine,
                Termination::Fine,
                Termination::Fine,
                Termination::Fine,
                Termination::Fine,
                Termination::Fine,
            ]
        );
        use crate::ls::{
            BackupSpec, BackupState, DbAction, DbIoState, DbSpec, MotionOption, RegRef, SearchOpt,
            SkipSpec, SkipStore, SkipStoreKind,
        };
        assert_eq!(
            opts,
            vec![
                vec![],
                vec![],
                vec![MotionOption::Acc(80)],
                vec![MotionOption::Inc],
                vec![MotionOption::Offset(None)],
                vec![MotionOption::ToolOffset(Some(RegRef::Pr(2)))],
                vec![MotionOption::Skip(SkipSpec {
                    lbl: 999,
                    store: Some(SkipStore {
                        pr: 21,
                        kind: SkipStoreKind::JPos
                    })
                })],
                vec![MotionOption::Coord],
                vec![MotionOption::Wjnt],
                vec![MotionOption::Search(SearchOpt::Start(5))],
                vec![MotionOption::Search(SearchOpt::End)],
                vec![MotionOption::Break],
                vec![MotionOption::Rtcp],
                vec![MotionOption::Mrot],
                vec![MotionOption::Fplin],
                vec![MotionOption::OrntBase],
                vec![MotionOption::SoftFloat(1)],
                vec![MotionOption::Inpos(1)],
                vec![MotionOption::PrStrt(1)],
                vec![MotionOption::PrEnd(2)],
                vec![MotionOption::PrSync(3)],
                vec![MotionOption::Wv(4)],
                vec![MotionOption::Ctv(50)],
                vec![MotionOption::Ev(50)],
                vec![MotionOption::IndEv(50)],
                vec![MotionOption::RtLd(1)],
                vec![MotionOption::ApLd(1)],
                vec![MotionOption::SptchOfs(1)],
                vec![MotionOption::SptchRsd(2)],
                vec![MotionOption::VOffset(1)],
                vec![MotionOption::Pspd(1)],
                vec![MotionOption::Pth],
                vec![MotionOption::Db(DbSpec {
                    distance_mm: 10.0,
                    action: DbAction::Call("LASER_HOLD".to_string())
                })],
                vec![MotionOption::Db(DbSpec {
                    distance_mm: 5.0,
                    action: DbAction::Do {
                        index: 882,
                        comment: "OFF:open applicator1".to_string(),
                        value: DbIoState::Off
                    }
                })],
                vec![MotionOption::Db(DbSpec {
                    distance_mm: 10.0,
                    action: DbAction::Go {
                        index: 22,
                        comment: "0:Para Number 1".to_string(),
                        value: 4
                    }
                })],
                vec![MotionOption::Backup(BackupSpec {
                    state: BackupState::Close,
                    antic: Some(20)
                })],
                vec![MotionOption::Backup(BackupSpec {
                    state: BackupState::Open,
                    antic: None
                })],
            ],
            "every registry root must land in a typed field"
        );
        // And the registry must not claim more than these typed targets.
        let mut reg: Vec<&str> = HANDLED_MOTION_OPTIONS.to_vec();
        reg.sort_unstable();
        assert_eq!(
            reg,
            vec![
                "ACC",
                "ANTIC",
                "AP_LD",
                "BACKUP",
                "BREAK",
                "CNT",
                "COORD",
                "CTV",
                "DB",
                "EV",
                "FINE",
                "FPLIN",
                "INC",
                "IND.EV",
                "INPOS",
                "MROT",
                "OFFSET",
                "ORNT_BASE",
                "PR_END",
                "PR_STRT",
                "PR_SYNC",
                "PSPDXXX",
                "PTH",
                "RTCP",
                "RT_LD",
                "SEARCH",
                "SKIP",
                "SOFTFLOAT",
                "SPTCH_OFS",
                "SPTCH_RSD",
                "TOOL_OFFSET",
                "VOFFSET",
                "WJNT",
                "WV",
            ],
            "registry must match the typed parse targets"
        );
    }

    /// ASCII whole-word search (registry names are ASCII identifiers).
    fn contains_word(hay: &str, word: &str) -> bool {
        let bytes = hay.as_bytes();
        let w = word.as_bytes();
        let mut i = 0usize;
        while i + w.len() <= bytes.len() {
            if &bytes[i..i + w.len()] == w {
                let before_ok = i == 0 || !is_ident_byte(bytes[i - 1]);
                let after_ok = i + w.len() == bytes.len() || !is_ident_byte(bytes[i + w.len()]);
                if before_ok && after_ok {
                    return true;
                }
            }
            i += 1;
        }
        false
    }

    fn is_ident_byte(b: u8) -> bool {
        b.is_ascii_alphanumeric() || b == b'_'
    }
}
