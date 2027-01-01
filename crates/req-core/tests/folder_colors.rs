//! The colours of folders in the tree: kept per workspace outside of it, and they go where the folder goes.

mod common;

use common::{Fixture, path};
use req_core::folder_colors::{FolderColors, set_folder_color};
use req_core::workspace_store::Workspace;
use req_core::workspace_trash::{move_to_trash, prune_trash, restore};

fn workspace(root: &std::path::Path, name: &str) -> Workspace {
    let ws = Workspace::open(root.join(name)).unwrap().with_data_dir(root.join("data"));
    ws.create_folder(&path("shop/users")).unwrap();
    ws.create_folder(&path("shopping")).unwrap();
    ws
}

#[test]
fn a_colour_is_kept_for_one_folder_of_one_workspace() {
    let f = Fixture::new();
    let (one, two) = (workspace(&f.dir, "one"), workspace(&f.dir, "two"));
    set_folder_color(&one, &path("shop"), Some("Red")).unwrap();
    set_folder_color(&two, &path("shop"), Some("Blue")).unwrap();
    let colors = FolderColors::load(&one);
    assert_eq!((colors.of(&path("shop")), colors.of(&path("Shop")), colors.of(&path("shop/users"))), (Some("Red"), Some("Red"), None));
    set_folder_color(&one, &path("shop"), None).unwrap();
    assert_eq!(FolderColors::load(&one), FolderColors::default());
    assert_eq!(FolderColors::load(&two).of(&path("shop")), Some("Blue"));
    // Nothing of it is in the workspace folder.
    assert!(std::fs::read_dir(one.root()).unwrap().all(|entry| entry.unwrap().file_type().unwrap().is_dir()));
}

#[test]
fn colours_follow_a_renamed_and_a_moved_folder() {
    let f = Fixture::new();
    let ws = workspace(&f.dir, "one");
    for (folder, color) in [("shop", "Red"), ("shop/users", "Green"), ("shopping", "Pink")] {
        set_folder_color(&ws, &path(folder), Some(color)).unwrap();
    }
    ws.rename(&path("shop"), &path("store")).unwrap();
    let colors = FolderColors::load(&ws);
    assert_eq!(["store", "store/users", "shopping", "shop"].map(|folder| colors.of(&path(folder))), [Some("Red"), Some("Green"), Some("Pink"), None]);
    ws.move_item(&path("store/users"), Some(&path("shopping")), None).unwrap();
    let colors = FolderColors::load(&ws);
    assert_eq!(["shopping/users", "store/users"].map(|folder| colors.of(&path(folder))), [Some("Green"), None]);
}

#[test]
fn a_damaged_file_means_no_colours() {
    let f = Fixture::new();
    let ws = workspace(&f.dir, "one");
    std::fs::create_dir_all(ws.data_dir()).unwrap();
    std::fs::write(ws.data_dir().join("folder-colors.json"), "{ not json").unwrap();
    assert_eq!(FolderColors::load(&ws), FolderColors::default());
    set_folder_color(&ws, &path("shop"), Some("Red")).unwrap();
    assert_eq!(FolderColors::load(&ws).of(&path("shop")), Some("Red"));
}

fn color(ws: &Workspace, folder: &str) -> Option<String> {
    FolderColors::load(ws).of(&path(folder)).map(str::to_string)
}

/// The file can still name a folder that was deleted outside the app.
#[test]
fn what_is_left_of_a_gone_folder_does_not_colour_the_one_that_takes_its_place() {
    let f = Fixture::new();
    let ws = workspace(&f.dir, "one");
    // The old name sorts before and after the new one.
    for (from, to) in [("shop", "store"), ("shopping", "aisle")] {
        set_folder_color(&ws, &path(to), Some("Blue")).unwrap();
        set_folder_color(&ws, &path(&format!("{to}/users")), Some("Blue")).unwrap();
        set_folder_color(&ws, &path(from), Some("Red")).unwrap();
        ws.rename(&path(from), &path(to)).unwrap();
        assert_eq!((color(&ws, to).as_deref(), color(&ws, &format!("{to}/users"))), (Some("Red"), None), "{from} -> {to}");
    }
    set_folder_color(&ws, &path("plain"), Some("Blue")).unwrap();
    set_folder_color(&ws, &path("store"), None).unwrap();
    ws.rename(&path("store"), &path("plain")).unwrap();
    assert_eq!(color(&ws, "plain"), None);
}

#[test]
fn a_colour_goes_to_the_trash_and_comes_back_with_its_folder() {
    let f = Fixture::new();
    let ws = workspace(&f.dir, "one");
    set_folder_color(&ws, &path("shop"), Some("Red")).unwrap();
    set_folder_color(&ws, &path("shop/users"), Some("Green")).unwrap();
    let entry = move_to_trash(&ws, &path("shop")).unwrap();
    ws.create_folder(&path("shop/users")).unwrap();
    assert_eq!((color(&ws, "shop"), color(&ws, "shop/users")), (None, None));
    let back = restore(&ws, &entry).unwrap();
    assert_eq!(back.as_str(), "shop (restored)");
    assert_eq!((color(&ws, back.as_str()).as_deref(), color(&ws, &format!("{back}/users")).as_deref()), (Some("Red"), Some("Green")));

    ws.delete(&back).unwrap();
    assert_eq!(FolderColors::load(&ws), FolderColors::default());
    set_folder_color(&ws, &path("shop"), Some("Red")).unwrap();
    move_to_trash(&ws, &path("shop")).unwrap();
    prune_trash(&ws, 0).unwrap();
    assert_eq!(FolderColors::load(&ws), FolderColors::default());
}

/// A folder in the file's place stands for a file that cannot be read just now.
#[test]
fn a_file_that_cannot_be_read_is_not_written_over() {
    let f = Fixture::new();
    let ws = workspace(&f.dir, "one");
    std::fs::create_dir_all(ws.data_dir().join("folder-colors.json")).unwrap();
    let error = set_folder_color(&ws, &path("shop"), Some("Red")).unwrap_err().to_string();
    assert!(error.contains("cannot read"), "{error}");
}
