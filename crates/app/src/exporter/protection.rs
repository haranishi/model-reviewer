use std::collections::HashMap;
use std::fs::{self, File};
use std::io;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use model_reviewer_core::identity::ModelIdentity;

/// コピーによる移動は内容で追い、出力への例外にはファイル自体の識別も要求する。
#[derive(Clone, Default)]
pub(crate) struct FileHistory {
    opened: Vec<ModelIdentity>,
    outputs: HashMap<PathBuf, (ModelIdentity, FileStamp)>,
}

impl FileHistory {
    pub(crate) fn remember_opened(&mut self, identity: &ModelIdentity) {
        if !self.opened.contains(identity) {
            self.opened.push(identity.clone());
        }
    }

    pub(crate) fn remember_output(
        &mut self,
        path: &Path,
        identity: &ModelIdentity,
        stamp: Option<FileStamp>,
    ) {
        if let Some(stamp) = stamp {
            self.outputs
                .insert(path.to_owned(), (identity.clone(), stamp));
        } else {
            self.outputs.remove(path);
        }
    }

    pub(crate) fn is_written_output(&self, path: &Path, identity: &ModelIdentity) -> bool {
        fs::canonicalize(path)
            .ok()
            .and_then(|path| self.outputs.get(&path))
            .is_some_and(|(written, stamp)| {
                written == identity && FileStamp::read(path).as_ref() == Some(stamp)
            })
    }

    /// このアプリが書き出して、その後だれも書き換えていないファイルか（内容は問わない）。
    pub(crate) fn is_own_output_path(&self, path: &Path) -> bool {
        fs::canonicalize(path)
            .ok()
            .and_then(|path| self.outputs.get(&path))
            .is_some_and(|(_, stamp)| FileStamp::read(path).as_ref() == Some(stamp))
    }

    pub(crate) fn protects_contents(&self, path: &Path) -> io::Result<bool> {
        let metadata = match fs::metadata(path) {
            Ok(metadata) => metadata,
            Err(err) if err.kind() == io::ErrorKind::NotFound => return Ok(false),
            Err(err) => return Err(err),
        };
        if !metadata.is_file()
            || !self
                .opened
                .iter()
                .any(|opened| opened.size_bytes == metadata.len())
        {
            return Ok(false);
        }
        let file = File::open(path)?;
        let stamp = FileStamp::from_file(&file);
        let identity = ModelIdentity::from_reader(file)?;
        if let Some(stamp) = stamp {
            stamp.check_path(path)?;
        }
        Ok(self.opened.contains(&identity) && !self.is_written_output(path, &identity))
    }
}

/// 保存先を選んだときの、保存先の様子（無かったか、在ったならどの版か）。書き終えて名前を
/// 付け替えるときに、同じ様子のままであることを確かめる。選んだ後にほかの誰かが作った・
/// 書き換えたファイルを、上書きしないためである。既定は「無かった」。
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Approved(Seen);

/// 「無い」「見分けられる」「見分けられない」を分ける。識別を出さない保存先（一部の共有
/// フォルダなど）でも、利用者が選んだ既存のファイルは上書きできる。作業中のファイルを守るのは
/// ここではなく、パスと内容の照合である。
#[derive(Clone, Debug, Default, PartialEq, Eq)]
enum Seen {
    #[default]
    Absent,
    /// 通常のファイルが在り、ファイルの識別が取れた。
    Known(FileStamp),
    /// 通常のファイルが在ったが、識別が取れない。大きさと更新時刻だけで版を見分ける。
    Unidentified {
        len: u64,
        modified: Option<SystemTime>,
    },
}

/// 通常のファイルでない保存先（フォルダ・パイプ・機器・切れたリンク）を断るときの文。
pub const NOT_A_REGULAR_FILE: &str = "保存先は通常のファイルではありません（フォルダ・パイプ・機器・切れたリンクには書き出せません）。別の名前を選んでください";

impl Approved {
    /// いまの保存先を見る。保存先を開かない（書き手のいないパイプを開くと、画面ごと止まる）。
    /// 通常のファイルでなければ、理由の文を返す。
    pub fn read(target: &Path) -> Result<Self, String> {
        let metadata = match fs::metadata(target) {
            Ok(metadata) => metadata,
            Err(err) if err.kind() == io::ErrorKind::NotFound => {
                // 切れたリンクは「無い」ではない（付け替えるとリンクそのものを置き換える）。
                return if fs::symlink_metadata(target).is_ok() {
                    Err(NOT_A_REGULAR_FILE.to_owned())
                } else {
                    Ok(Self(Seen::Absent))
                };
            }
            Err(err) => {
                return Err(format!(
                    "保存先を確認できません（{}）",
                    crate::loader::io_error_ja(&err)
                ));
            }
        };
        if !metadata.is_file() {
            return Err(NOT_A_REGULAR_FILE.to_owned());
        }
        Ok(Self(match FileStamp::read(target) {
            Some(stamp) => Seen::Known(stamp),
            None => Seen::Unidentified {
                len: metadata.len(),
                modified: metadata.modified().ok(),
            },
        }))
    }

    /// 選んだときに、保存先に何も無かったか。
    pub(crate) fn was_absent(&self) -> bool {
        self.0 == Seen::Absent
    }

    /// 保存先が、選んだときと同じ様子か。`look` は保存先の見方（ふつうは `Approved::read`）。
    pub(crate) fn still_holds(
        &self,
        target: &Path,
        look: &dyn Fn(&Path) -> Result<Self, String>,
    ) -> bool {
        look(target).as_ref() == Ok(self)
    }

    /// 識別が取れない保存先の様子（試験用）。
    #[cfg(test)]
    pub(crate) fn unidentified(target: &Path) -> Self {
        let metadata = fs::metadata(target).expect("metadata");
        Self(Seen::Unidentified {
            len: metadata.len(),
            modified: metadata.modified().ok(),
        })
    }
}

/// 出力の名前が外部で別のファイルに再利用されても、同じ出力と誤認しない。
/// 書き出し後にハンドルを持ち続けると、削除した領域の解放や次の置き換えを妨げる。
/// 更新時刻を保ったまま中身を替える同期があるので、大きさも版の見分けに入れる。
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct FileStamp {
    volume: u64,
    id: u128,
    modified: SystemTime,
    len: u64,
}

impl FileStamp {
    /// 通常のファイルの識別。Unix では開かずに読む（パイプを開いて待たないため）。
    pub(crate) fn read(path: &Path) -> Option<Self> {
        let metadata = fs::metadata(path).ok()?;
        if !metadata.is_file() {
            return None;
        }
        #[cfg(unix)]
        {
            Self::from_metadata(&metadata)
        }
        #[cfg(not(unix))]
        {
            Self::from_file(&File::open(path).ok()?)
        }
    }

    pub(crate) fn check_path(&self, path: &Path) -> io::Result<()> {
        if Self::read(path).as_ref() != Some(self) {
            return Err(io::Error::other("照合中に保存先が変わりました"));
        }
        Ok(())
    }

    #[cfg(unix)]
    fn from_metadata(metadata: &fs::Metadata) -> Option<Self> {
        use std::os::unix::fs::MetadataExt;
        Some(Self {
            volume: metadata.dev(),
            id: u128::from(metadata.ino()),
            modified: metadata.modified().ok()?,
            len: metadata.len(),
        })
    }

    pub(crate) fn from_file(file: &File) -> Option<Self> {
        let metadata = file.metadata().ok()?;
        #[cfg(unix)]
        {
            Self::from_metadata(&metadata)
        }
        #[cfg(windows)]
        {
            let (volume, id) = windows_file_id(file)?;
            Some(Self {
                volume,
                id,
                modified: metadata.modified().ok()?,
                len: metadata.len(),
            })
        }
    }
}

#[cfg(windows)]
fn windows_file_id(file: &File) -> Option<(u64, u128)> {
    use std::ffi::c_void;
    use std::os::windows::io::AsRawHandle;

    #[repr(C)]
    #[derive(Default)]
    struct FileIdInfo {
        volume: u64,
        id: [u8; 16],
    }
    const FILE_ID_INFO_CLASS: i32 = 18;
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn GetFileInformationByHandleEx(
            handle: *mut c_void,
            class: i32,
            info: *mut c_void,
            size: u32,
        ) -> i32;
    }

    let mut info = FileIdInfo::default();
    // ハンドルは呼び出し中有効で、出力先は FILE_ID_INFO と同じ配置・大きさを持つ。
    let ok = unsafe {
        GetFileInformationByHandleEx(
            file.as_raw_handle(),
            FILE_ID_INFO_CLASS,
            (&raw mut info).cast(),
            size_of::<FileIdInfo>() as u32,
        )
    };
    (ok != 0).then_some((info.volume, u128::from_le_bytes(info.id)))
}

#[cfg(test)]
mod tests {
    use std::io::Write;

    use super::*;
    use crate::exporter::{ExportFailure, create_temp};

    fn scratch(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "model-reviewer-protection-{name}-{}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn commit(target: &Path, approved: &Approved) -> Result<(), ExportFailure> {
        let (mut file, temp) = create_temp(target).unwrap();
        file.write_all(b"new").unwrap();
        drop(file);
        temp.commit(target, approved)
    }

    /// 一時ファイルは本人だけが読める許可で作り、確定のときに、元のファイルの許可（新しい
    /// 保存先なら既定の許可）を付ける。
    #[cfg(unix)]
    #[test]
    fn the_temp_file_is_private_until_it_is_committed() {
        use std::os::unix::fs::PermissionsExt;
        let mode = |path: &Path| fs::metadata(path).unwrap().permissions().mode() & 0o777;
        let dir = scratch("private-temp");
        // 既定の許可（umask で決まる）は、ふつうに作ったファイルで知る。
        let plain = dir.join("plain");
        fs::write(&plain, b"").unwrap();
        for original in [None, Some(0o640), Some(0o600), Some(0o664)] {
            let target = dir.join("out.glb");
            let _ = fs::remove_file(&target);
            if let Some(original) = original {
                fs::write(&target, b"old").unwrap();
                fs::set_permissions(&target, fs::Permissions::from_mode(original)).unwrap();
            }
            let approved = Approved::read(&target).unwrap();
            let (mut file, temp) = create_temp(&target).unwrap();
            file.write_all(b"new").unwrap();
            let written = fs::read_dir(&dir)
                .unwrap()
                .filter_map(Result::ok)
                .map(|entry| entry.path())
                .find(|path| path.extension().is_some_and(|ext| ext == "tmp"))
                .unwrap();
            assert_eq!(mode(&written), 0o600, "書いている間の許可が広い");
            drop(file);
            temp.commit(&target, &approved).unwrap();
            assert_eq!(fs::read(&target).unwrap(), b"new");
            assert_eq!(
                mode(&target),
                original.unwrap_or(mode(&plain)),
                "{original:?}"
            );
        }
        // 状態・レビュー・終了報告の確定（`replace`）は、今までどおり既定の許可にする。
        let state = dir.join("state.json");
        let (file, temp) = create_temp(&state).unwrap();
        drop(file);
        temp.replace(&state).unwrap();
        assert_eq!(mode(&state), mode(&plain));
        fs::remove_dir_all(dir).unwrap();
    }

    /// 更新時刻を保ったまま大きさが変わったファイルは、選んだ版とは別の版として扱う。
    #[test]
    fn a_version_with_the_same_time_and_another_size_is_not_replaced() {
        let dir = scratch("size");
        let target = dir.join("out.stl");
        fs::write(&target, b"approved").unwrap();
        let modified = fs::metadata(&target).unwrap().modified().unwrap();
        let approved = Approved::read(&target).unwrap();
        // 同じファイル（同じ識別）に書き足し、時刻を戻す。
        let mut file = fs::OpenOptions::new().append(true).open(&target).unwrap();
        file.write_all(b" and more").unwrap();
        file.set_modified(modified).unwrap();
        drop(file);
        assert_eq!(fs::metadata(&target).unwrap().modified().unwrap(), modified);
        assert!(matches!(
            commit(&target, &approved),
            Err(ExportFailure::DestinationChanged)
        ));
        assert_eq!(fs::read(&target).unwrap(), b"approved and more");
        let _ = fs::remove_dir_all(&dir);
    }

    /// 識別が取れない保存先でも、選んだ既存のファイルは上書きできる。版が変われば置き換えない。
    #[test]
    fn an_existing_file_without_an_identity_can_still_be_replaced() {
        let dir = scratch("unidentified");
        let target = dir.join("out.stl");
        fs::write(&target, b"old").unwrap();
        let approved = Approved::unidentified(&target);
        assert!(!approved.was_absent());
        // 識別が取れる所では、同じ様子でも「見分けられない」とは一致しない。試験では、識別を
        // 取らない読み方に合わせて比べる。
        assert!(commit_unidentified(&target, &approved).is_ok());
        assert_eq!(fs::read(&target).unwrap(), b"new");
        let approved = Approved::unidentified(&target);
        fs::write(&target, b"someone else wrote more").unwrap();
        assert!(matches!(
            commit_unidentified(&target, &approved),
            Err(ExportFailure::DestinationChanged)
        ));
        assert_eq!(fs::read(&target).unwrap(), b"someone else wrote more");
        let _ = fs::remove_dir_all(&dir);
    }

    fn commit_unidentified(target: &Path, approved: &Approved) -> Result<(), ExportFailure> {
        let (mut file, temp) = create_temp(target).unwrap();
        file.write_all(b"new").unwrap();
        drop(file);
        temp.commit_with(target, approved, &|path| Ok(Approved::unidentified(path)))
    }

    /// 無い・通常のファイル・通常のファイルでないものを区別する。
    #[test]
    fn absent_regular_and_other_destinations_are_told_apart() {
        let dir = scratch("kinds");
        assert!(Approved::read(&dir.join("none.glb")).unwrap().was_absent());
        let file = dir.join("some.glb");
        fs::write(&file, b"x").unwrap();
        assert!(!Approved::read(&file).unwrap().was_absent());
        assert_eq!(Approved::read(&dir), Err(NOT_A_REGULAR_FILE.to_owned()));
        let _ = fs::remove_dir_all(&dir);
    }
}
