use calamine::{Reader, open_workbook_auto};

fn main() -> anyhow::Result<()> {
    let path = std::env::args()
        .nth(1)
        .expect("usage: cargo run --example inspect_xls -- <file.xls>");
    let mut workbook = open_workbook_auto(path)?;
    for sheet in workbook.sheet_names().to_owned() {
        println!("sheet: {sheet}");
        let range = workbook.worksheet_range(&sheet)?;
        for (index, row) in range.rows().enumerate().take(80) {
            let cells = row
                .iter()
                .map(|cell| cell.to_string())
                .collect::<Vec<_>>()
                .join(" | ");
            println!("{index:03}: {cells}");
        }
    }
    Ok(())
}
