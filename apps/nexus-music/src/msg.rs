//! What the window can be told, and the names of its places.

use crate::worker::WorkDone;
use nexus_app::KeyPress;
use nexus_music::hub::Update;
use nexus_music::model::Sort;
use std::path::PathBuf;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Screen {
    Library,
    NowPlaying,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Section {
    Recent,
    Songs,
    Albums,
    Artists,
    Genres,
    Folders,
    Favourites,
    Playlist(PathBuf),
}

impl Section {
    pub const FIXED: [Section; 7] = [
        Self::Recent,
        Self::Songs,
        Self::Albums,
        Self::Artists,
        Self::Genres,
        Self::Folders,
        Self::Favourites,
    ];

    pub fn name(&self) -> String {
        match self {
            Self::Recent => "Recently added".into(),
            Self::Songs => "Songs".into(),
            Self::Albums => "Albums".into(),
            Self::Artists => "Artists".into(),
            Self::Genres => "Genres".into(),
            Self::Folders => "Folders".into(),
            Self::Favourites => "Favourites".into(),
            Self::Playlist(p) => nexus_music::playlist::name(p),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Detail {
    Album(String),
    Artist(String),
    Genre(String),
    Folder(String),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SidePanel {
    Queue,
    Sound,
}

#[derive(Debug, Clone)]
pub enum Sheet {
    NewPlaylist { name: String, seed: Option<PathBuf> },
    RenamePlaylist { path: PathBuf, name: String },
    DeletePlaylist { path: PathBuf, name: String },
    AddFolder { dir: PathBuf, entries: Vec<PathBuf> },
}

#[derive(Debug, Clone)]
pub enum Msg {
    Hub(Update),
    Work(WorkDone),
    Screen(Screen),
    Section(Section),
    OpenDetail(Detail),
    BackDetail,
    SectionMenu,
    ToggleSide(SidePanel),
    ToggleMini,
    Query(String),
    SortBy(Sort),
    PlayAll(bool),
    PlayRow(usize),
    PlayNext(PathBuf),
    Enqueue(PathBuf),
    Toggle,
    Next,
    Prev,
    SeekPreview(u32),
    SeekCommit,
    SeekAt(u32),
    SeekBy(i32),
    Volume(u32),
    ToggleShuffle,
    CycleRepeat,
    Preset(usize),
    Band(usize, f32),
    Speed(f64),
    Level(bool),
    Sleep(u32),
    DragStart(usize),
    DragOver(usize),
    DragEnd,
    QueueRemove(usize),
    QueueClear,
    QueueScrolled(f32, f32),
    ToggleFavourite(PathBuf),
    ToggleFavouriteCurrent,
    TrackMenu(PathBuf),
    PlaylistPicker(PathBuf),
    NewPlaylist(Option<PathBuf>),
    RenamePlaylistPrompt(PathBuf),
    DeletePlaylistPrompt(PathBuf),
    SheetInput(String),
    SheetConfirm,
    AddToPlaylist(PathBuf, PathBuf),
    RemoveFromPlaylist(PathBuf, PathBuf),
    FolderMenu,
    OpenAddFolder,
    BrowseFolder(PathBuf),
    ForgetFolder(PathBuf),
    CloseSheet,
    Scrolled(f32, f32),
    ListResized(f32, f32),
    Open(Vec<String>),
    Key(KeyPress),
    Closing,
    Quit,
}
