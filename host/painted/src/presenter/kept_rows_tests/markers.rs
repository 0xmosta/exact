//! A list item's row draws the number its list gives it, which counts the
//! item's siblings.
use super::*;

/// Taps `button`, paints a frame and returns the numbers it painted, in
/// paint order.
fn numbers_after(p: &mut Presenter<()>, heard: &RefCell<Heard>, button: &str) -> Vec<String> {
    let k = p.host.kernel();
    let button = k.node_by_key(k.find_by_test_id(button)[0]).unwrap().id;
    heard.borrow_mut().text.clear();
    p.tap(button).unwrap();
    p.frame();
    let mut heard = heard.borrow_mut();
    let numbers = heard.text.drain(..).filter(|text| text.ends_with('.'));
    numbers.collect()
}

/// Boots `list`, a list's source down to its `ol` line, with its items at
/// `indent`, where they are rows. "Added" enters the numbering after "One"
/// and leaves it, then "Two" does: the rows after each are painted again,
/// and "One" is not.
fn the_rows_after_the_item_renumber(list: &str, indent: &str) {
    let source = format!(
        r#"component App
  state extra = false
  state flat = false
  action add
    extra = not extra
  action flatten
    flat = not flat
  view
    column
      button "Add" testId="add" press=add
      button "Flatten" testId="flatten" press=flatten
      {list}
{indent}li "One"
{indent}if extra
{indent}  li "Added"
{indent}li "Two" display=(flat ? "block" : none)
{indent}li "Three"
"#
    );
    let (mut p, error) = Presenter::boot_with_fixture_fonts(
        &crate::test_plan(&source),
        (),
        (320., 480.),
        1.,
        PathBuf::new(),
        PainterChoice::Cpu,
    )
    .unwrap();
    assert!(error.is_none(), "{error:?}");
    let heard = Rc::new(RefCell::new(Heard::default()));
    p.brush.replace_backend(Box::new(Keeps {
        heard: heard.clone(),
        row: 0,
    }));
    p.frame();
    let painted =
        ["add", "add", "flatten", "flatten"].map(|button| numbers_after(&mut p, &heard, button));
    let expected: [&[&str]; 4] = [&["2.", "3.", "4."], &["2.", "3."], &["2."], &["2.", "3."]];
    assert_eq!(painted, expected);
}

#[test]
fn a_list_that_scrolls_renumbers_the_rows_after_an_item_that_enters_or_leaves_its_numbering() {
    the_rows_after_the_item_renumber(r#"ol width=200 height=300 overflow-y="auto""#, "        ");
}

#[test]
fn a_scrollers_only_child_renumbers_the_rows_after_an_item_that_enters_or_leaves_its_numbering() {
    the_rows_after_the_item_renumber("scroll width=200 height=300\n        ol", "          ");
}
