use std::path::Path as FilePath;
use mycelium_control::test_support::typst::*;
use std::os::unix::fs::PermissionsExt;

fn fake_typst(directory: &FilePath) -> String {
    let path = directory.join("typst");

    std::fs::write(
        &path,
        "#!/bin/sh\nif grep -q BROKEN main.typ; then echo 'main.typ:16:24: error: unclosed delimiter' >&2; exit 1; fi\nprintf '<svg>1</svg>' > out-1.svg\nprintf '<svg>2</svg>' > out-2.svg\nprintf '%%PDF' > out.pdf\n",
    )
    .unwrap();
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();

    path.to_string_lossy().into_owned()
}

#[tokio::test]
async fn a_compiling_document_returns_every_page() {
    let directory = tempfile::tempdir().unwrap();
    let binary = fake_typst(directory.path());
    let outcome = compile(&binary, directory.path(), "= Title", Format::Svg).await.unwrap();

    match outcome {
        Outcome::Compiled(pages) => assert_eq!(pages, vec![b"<svg>1</svg>".to_vec(), b"<svg>2</svg>".to_vec()]),
        Outcome::Failed(diagnostics) => panic!("{diagnostics:?}"),
    }
}

#[tokio::test]
async fn a_document_that_does_not_compile_returns_the_line_and_column() {
    let directory = tempfile::tempdir().unwrap();
    let binary = fake_typst(directory.path());
    let outcome = compile(&binary, directory.path(), "BROKEN [24 min,", Format::Svg).await.unwrap();

    match outcome {
        Outcome::Failed(diagnostics) => assert_eq!(diagnostics, vec![Diagnostic { line: 16, column: 24, message: "unclosed delimiter".into() }]),
        Outcome::Compiled(_) => panic!("compiled"),
    }
}

#[tokio::test]
async fn only_a_few_documents_compile_at_the_same_time() {
    let directory = tempfile::tempdir().unwrap();
    let log = directory.path().join("overlap.log");
    let binary = directory.path().join("slow-typst");

    std::fs::write(&binary, format!("#!/bin/sh\necho start >> {log}\nsleep 0.3\necho end >> {log}\nprintf '%%PDF' > out.pdf\n", log = log.display())).unwrap();
    std::fs::set_permissions(&binary, std::fs::Permissions::from_mode(0o755)).unwrap();

    let binary = binary.to_string_lossy().into_owned();
    let compiles = (0..MOST_CONCURRENT_COMPILES * 2).map(|_| compile(&binary, directory.path(), "= Title", Format::Pdf));

    for outcome in futures_util::future::join_all(compiles).await {
        outcome.unwrap();
    }

    let mut running = 0;
    let mut most = 0;

    for line in std::fs::read_to_string(&log).unwrap().lines() {
        running += if line == "start" { 1 } else { -1 };
        most = most.max(running);
    }

    assert!(most <= MOST_CONCURRENT_COMPILES as i32, "{most} compiles ran at once");
}

#[tokio::test]
async fn a_missing_compiler_says_how_to_install_it() {
    let directory = tempfile::tempdir().unwrap();
    let error = compile("/nonexistent/typst", directory.path(), "= Title", Format::Pdf).await.unwrap_err();

    assert!(error.message().contains("MYCELIUM_TYPST"));
}
