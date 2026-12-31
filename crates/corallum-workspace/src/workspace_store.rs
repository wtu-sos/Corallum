//! Persistent named workspace CRUD backed by `<config_dir>/workspaces/<uuid>.json`.

use std::path::{Path, PathBuf};

use chrono::Utc;
use uuid::Uuid;

use crate::{RepoEntry, RepoGroup, Workspace, workspace_file_path, workspaces_dir};

/// Errors returned by [`WorkspaceStore`].
#[derive(Debug, thiserror::Error)]
pub enum WorkspaceStoreError {
    /// File-system error while reading or writing a workspace file.
    #[error("workspace storage I/O error: {0}")]
    Io(#[from] std::io::Error),
    /// JSON serialization error.
    #[error("workspace JSON error: {0}")]
    Json(#[from] serde_json::Error),
    /// Referenced workspace ID does not exist.
    #[error("workspace not found: {0}")]
    NotFound(Uuid),
}

/// Manages named [`Workspace`] files under `<config_dir>/workspaces/`.
#[derive(Debug, Clone)]
pub struct WorkspaceStore {
    dir: PathBuf,
    workspaces: Vec<Workspace>,
    skipped_files: Vec<PathBuf>,
}

impl WorkspaceStore {
    /// Load all valid workspace JSON files under `<config_dir>/workspaces/`.
    ///
    /// Corrupted JSON files are skipped without panicking and recorded in
    /// [`skipped_files`](Self::skipped_files).
    pub fn load(config_dir: &Path) -> Self {
        Self::load_from_dir(workspaces_dir(config_dir))
    }

    /// Load workspaces directly from an explicit directory.
    pub fn load_from_dir(dir: PathBuf) -> Self {
        let mut workspaces = Vec::new();
        let mut skipped_files = Vec::new();

        if let Ok(entries) = std::fs::read_dir(&dir) {
            for entry in entries.flatten() {
                let path = entry.path();
                if path.extension().and_then(|ext| ext.to_str()) != Some("json") {
                    continue;
                }
                match std::fs::read_to_string(&path)
                    .ok()
                    .and_then(|text| Workspace::from_json(&text).ok())
                {
                    Some(workspace) => workspaces.push(workspace),
                    None => skipped_files.push(path),
                }
            }
        }
        workspaces.sort_by_key(|a| a.name.to_lowercase());
        Self {
            dir,
            workspaces,
            skipped_files,
        }
    }

    /// Create an empty store rooted at `dir`.
    pub fn empty_at(dir: PathBuf) -> Self {
        Self {
            dir,
            workspaces: Vec::new(),
            skipped_files: Vec::new(),
        }
    }

    /// Backing directory holding `<uuid>.json` files.
    pub fn dir(&self) -> &Path {
        &self.dir
    }

    /// Paths of corrupted workspace JSON files skipped during [`load`](Self::load).
    pub fn skipped_files(&self) -> &[PathBuf] {
        &self.skipped_files
    }

    /// All loaded workspaces, sorted by name.
    pub fn list(&self) -> &[Workspace] {
        &self.workspaces
    }

    /// Look up a workspace by id.
    pub fn get(&self, id: Uuid) -> Option<&Workspace> {
        self.workspaces.iter().find(|ws| ws.id == id)
    }

    /// Mutably look up a workspace by id.
    pub fn get_mut(&mut self, id: Uuid) -> Option<&mut Workspace> {
        self.workspaces.iter_mut().find(|ws| ws.id == id)
    }

    /// Create, persist, and return a new named workspace.
    pub fn create(
        &mut self,
        name: impl Into<String>,
        color: Option<String>,
    ) -> Result<Workspace, WorkspaceStoreError> {
        let mut ws = Workspace::new(name);
        ws.color = color.filter(|c| !c.trim().is_empty());
        self.save_workspace(&ws)?;
        self.workspaces.push(ws.clone());
        self.sort();
        Ok(ws)
    }

    /// Insert or replace an existing workspace (e.g. from `.gitworkspace` import)
    /// and persist it atomically.
    pub fn upsert(&mut self, mut workspace: Workspace) -> Result<(), WorkspaceStoreError> {
        workspace.updated_at = Utc::now();
        self.save_workspace(&workspace)?;
        if let Some(existing) = self.workspaces.iter_mut().find(|ws| ws.id == workspace.id) {
            *existing = workspace;
        } else {
            self.workspaces.push(workspace);
        }
        self.sort();
        Ok(())
    }

    /// Persist the in-memory workspace matching `id`.
    pub fn save_by_id(&mut self, id: Uuid) -> Result<(), WorkspaceStoreError> {
        let ws = self
            .workspaces
            .iter_mut()
            .find(|ws| ws.id == id)
            .ok_or(WorkspaceStoreError::NotFound(id))?;
        ws.updated_at = Utc::now();
        let snapshot = ws.clone();
        self.save_workspace(&snapshot)?;
        self.sort();
        Ok(())
    }

    /// Rename and/or recolor a workspace and save it.
    pub fn update_meta(
        &mut self,
        id: Uuid,
        name: impl Into<String>,
        color: Option<String>,
    ) -> Result<(), WorkspaceStoreError> {
        let ws = self
            .workspaces
            .iter_mut()
            .find(|ws| ws.id == id)
            .ok_or(WorkspaceStoreError::NotFound(id))?;
        ws.name = name.into();
        ws.color = color.filter(|c| !c.trim().is_empty());
        ws.updated_at = Utc::now();
        let snapshot = ws.clone();
        self.save_workspace(&snapshot)?;
        self.sort();
        Ok(())
    }

    /// Delete a workspace from memory and remove its JSON file from disk.
    pub fn delete(&mut self, id: Uuid) -> Result<bool, WorkspaceStoreError> {
        let before = self.workspaces.len();
        self.workspaces.retain(|ws| ws.id != id);
        let file = self.file_path(&id);
        if file.exists() {
            std::fs::remove_file(file)?;
        }
        Ok(self.workspaces.len() != before)
    }

    /// Add a group to a workspace and persist.
    pub fn add_group(
        &mut self,
        workspace_id: Uuid,
        name: impl Into<String>,
    ) -> Result<RepoGroup, WorkspaceStoreError> {
        let group = RepoGroup {
            id: Uuid::new_v4().simple().to_string()[..8].to_string(),
            name: name.into(),
            collapsed: false,
        };
        let ws = self
            .get_mut(workspace_id)
            .ok_or(WorkspaceStoreError::NotFound(workspace_id))?;
        ws.groups.push(group.clone());
        self.save_by_id(workspace_id)?;
        Ok(group)
    }

    /// Rename a group and persist.
    pub fn rename_group(
        &mut self,
        workspace_id: Uuid,
        group_id: &str,
        new_name: impl Into<String>,
    ) -> Result<bool, WorkspaceStoreError> {
        let ws = self
            .get_mut(workspace_id)
            .ok_or(WorkspaceStoreError::NotFound(workspace_id))?;
        let Some(group) = ws.groups.iter_mut().find(|g| g.id == group_id) else {
            return Ok(false);
        };
        group.name = new_name.into();
        self.save_by_id(workspace_id)?;
        Ok(true)
    }

    /// Toggle a group's collapsed state and persist.
    pub fn toggle_group_collapsed(
        &mut self,
        workspace_id: Uuid,
        group_id: &str,
    ) -> Result<Option<bool>, WorkspaceStoreError> {
        let ws = self
            .get_mut(workspace_id)
            .ok_or(WorkspaceStoreError::NotFound(workspace_id))?;
        let Some(group) = ws.groups.iter_mut().find(|g| g.id == group_id) else {
            return Ok(None);
        };
        group.collapsed = !group.collapsed;
        let collapsed = group.collapsed;
        self.save_by_id(workspace_id)?;
        Ok(Some(collapsed))
    }

    /// Delete a group, unassigning member repositories (`group_id = None`)
    /// without removing them from the workspace.
    pub fn delete_group(
        &mut self,
        workspace_id: Uuid,
        group_id: &str,
    ) -> Result<bool, WorkspaceStoreError> {
        let ws = self
            .get_mut(workspace_id)
            .ok_or(WorkspaceStoreError::NotFound(workspace_id))?;
        let before = ws.groups.len();
        ws.groups.retain(|g| g.id != group_id);
        for repo in &mut ws.repos {
            if repo.group_id.as_deref() == Some(group_id) {
                repo.group_id = None;
            }
        }
        if ws.groups.len() != before {
            self.save_by_id(workspace_id)?;
            Ok(true)
        } else {
            Ok(false)
        }
    }

    /// Add (or update if path already exists) a repository entry in a workspace.
    pub fn upsert_repo(
        &mut self,
        workspace_id: Uuid,
        entry: RepoEntry,
    ) -> Result<(), WorkspaceStoreError> {
        let ws = self
            .get_mut(workspace_id)
            .ok_or(WorkspaceStoreError::NotFound(workspace_id))?;
        if let Some(existing) = ws
            .repos
            .iter_mut()
            .find(|r| same_path(&r.path, &entry.path))
        {
            *existing = entry;
        } else {
            ws.repos.push(entry);
        }
        self.save_by_id(workspace_id)
    }

    /// Remove a repository entry from a workspace by path.
    pub fn remove_repo(
        &mut self,
        workspace_id: Uuid,
        path: &Path,
    ) -> Result<bool, WorkspaceStoreError> {
        let ws = self
            .get_mut(workspace_id)
            .ok_or(WorkspaceStoreError::NotFound(workspace_id))?;
        let before = ws.repos.len();
        ws.repos.retain(|r| !same_path(&r.path, path));
        if ws.repos.len() != before {
            self.save_by_id(workspace_id)?;
            Ok(true)
        } else {
            Ok(false)
        }
    }

    /// Toggle pin state for a repository in a workspace.
    pub fn toggle_repo_pin(
        &mut self,
        workspace_id: Uuid,
        path: &Path,
    ) -> Result<Option<bool>, WorkspaceStoreError> {
        let ws = self
            .get_mut(workspace_id)
            .ok_or(WorkspaceStoreError::NotFound(workspace_id))?;
        let Some(repo) = ws.repos.iter_mut().find(|r| same_path(&r.path, path)) else {
            return Ok(None);
        };
        repo.pinned = !repo.pinned;
        let pinned = repo.pinned;
        self.save_by_id(workspace_id)?;
        Ok(Some(pinned))
    }

    /// Update a repository's alias and/or group assignment.
    pub fn update_repo_meta(
        &mut self,
        workspace_id: Uuid,
        path: &Path,
        alias: Option<String>,
        group_id: Option<String>,
        remote_url_hint: Option<String>,
    ) -> Result<bool, WorkspaceStoreError> {
        let ws = self
            .get_mut(workspace_id)
            .ok_or(WorkspaceStoreError::NotFound(workspace_id))?;
        let Some(repo) = ws.repos.iter_mut().find(|r| same_path(&r.path, path)) else {
            return Ok(false);
        };
        repo.alias = alias.filter(|s| !s.trim().is_empty());
        repo.group_id = group_id.filter(|s| !s.trim().is_empty());
        repo.remote_url_hint = remote_url_hint.filter(|s| !s.trim().is_empty());
        self.save_by_id(workspace_id)?;
        Ok(true)
    }

    /// Reorder a repository entry inside `workspace.repos`.
    pub fn move_repo(
        &mut self,
        workspace_id: Uuid,
        from_index: usize,
        to_index: usize,
    ) -> Result<bool, WorkspaceStoreError> {
        let ws = self
            .get_mut(workspace_id)
            .ok_or(WorkspaceStoreError::NotFound(workspace_id))?;
        if from_index >= ws.repos.len() || to_index >= ws.repos.len() || from_index == to_index {
            return Ok(false);
        }
        let item = ws.repos.remove(from_index);
        ws.repos.insert(to_index, item);
        self.save_by_id(workspace_id)?;
        Ok(true)
    }

    fn file_path(&self, id: &Uuid) -> PathBuf {
        // When `dir` is `<config_dir>/workspaces`, match `workspace_file_path`.
        if let Some(parent) = self.dir.parent()
            && self.dir.file_name().and_then(|n| n.to_str()) == Some("workspaces")
        {
            return workspace_file_path(parent, id);
        }
        self.dir.join(format!("{id}.json"))
    }

    fn save_workspace(&self, workspace: &Workspace) -> Result<(), WorkspaceStoreError> {
        std::fs::create_dir_all(&self.dir)?;
        let target = self.file_path(&workspace.id);
        let json = workspace.to_json_pretty()?;
        let temp = self
            .dir
            .join(format!("{}.json.tmp-{}", workspace.id, std::process::id()));
        std::fs::write(&temp, json)?;
        std::fs::rename(&temp, &target)?;
        Ok(())
    }

    fn sort(&mut self) {
        self.workspaces.sort_by_key(|a| a.name.to_lowercase());
    }
}

fn same_path(a: &Path, b: &Path) -> bool {
    if a == b {
        return true;
    }
    #[cfg(windows)]
    {
        a.to_string_lossy()
            .replace('/', "\\")
            .eq_ignore_ascii_case(&b.to_string_lossy().replace('/', "\\"))
    }
    #[cfg(not(windows))]
    {
        false
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn workspace_crud_groups_and_persistence_round_trip() {
        let dir = tempfile::tempdir().expect("temp config");
        let mut store = WorkspaceStore::load(dir.path());
        assert!(store.list().is_empty());

        let ws = store
            .create("游戏项目", Some("#4F8EF7".to_string()))
            .expect("create ws");
        let g1 = store.add_group(ws.id, "核心服务").expect("g1");
        let g2 = store.add_group(ws.id, "工具链").expect("g2");
        store
            .toggle_group_collapsed(ws.id, &g2.id)
            .expect("collapse g2");

        store
            .upsert_repo(
                ws.id,
                RepoEntry {
                    path: PathBuf::from(r"D:\team\client"),
                    alias: Some("Client".to_string()),
                    pinned: true,
                    group_id: Some(g1.id.clone()),
                    remote_url_hint: Some("https://example.com/client.git".to_string()),
                    last_opened: None,
                },
            )
            .expect("add r1");
        store
            .upsert_repo(
                ws.id,
                RepoEntry {
                    path: PathBuf::from(r"D:\team\server"),
                    alias: None,
                    pinned: false,
                    group_id: Some(g1.id.clone()),
                    remote_url_hint: None,
                    last_opened: None,
                },
            )
            .expect("add r2");
        store
            .upsert_repo(
                ws.id,
                RepoEntry {
                    path: PathBuf::from(r"D:\team\tools"),
                    alias: None,
                    pinned: false,
                    group_id: Some(g2.id.clone()),
                    remote_url_hint: None,
                    last_opened: None,
                },
            )
            .expect("add r3");

        let reloaded = WorkspaceStore::load(dir.path());
        assert_eq!(reloaded.list().len(), 1);
        let rws = reloaded.get(ws.id).expect("reloaded ws");
        assert_eq!(rws.name, "游戏项目");
        assert_eq!(rws.color.as_deref(), Some("#4F8EF7"));
        assert_eq!(rws.groups.len(), 2);
        assert!(!rws.groups[0].collapsed);
        assert!(rws.groups[1].collapsed);
        assert_eq!(rws.repos.len(), 3);
        assert!(rws.repos[0].pinned);
        assert_eq!(rws.repos[0].alias.as_deref(), Some("Client"));

        // Deleting a group unassigns members without removing them.
        assert!(store.delete_group(ws.id, &g1.id).expect("delete g1"));
        let after = store.get(ws.id).unwrap();
        assert_eq!(after.groups.len(), 1);
        assert_eq!(after.repos.len(), 3);
        assert!(after.repos[0].group_id.is_none());
        assert!(after.repos[1].group_id.is_none());
        assert_eq!(after.repos[2].group_id.as_deref(), Some(g2.id.as_str()));

        // Reorder and delete workspace.
        assert!(store.move_repo(ws.id, 0, 2).expect("move"));
        assert_eq!(
            store.get(ws.id).unwrap().repos[2].path,
            PathBuf::from(r"D:\team\client")
        );
        assert!(store.delete(ws.id).expect("delete ws"));
        assert!(WorkspaceStore::load(dir.path()).list().is_empty());
    }

    #[test]
    fn corrupted_workspace_file_is_skipped_gracefully() {
        let dir = tempfile::tempdir().expect("temp config");
        let mut store = WorkspaceStore::load(dir.path());
        let valid = store.create("Valid", None).expect("create");

        let bad_file = workspaces_dir(dir.path()).join("corrupt.json");
        std::fs::write(&bad_file, "{ not valid json").unwrap();

        let reloaded = WorkspaceStore::load(dir.path());
        assert_eq!(reloaded.list().len(), 1);
        assert_eq!(reloaded.list()[0].id, valid.id);
        assert_eq!(reloaded.skipped_files(), &[bad_file]);
    }

    #[test]
    fn repo_and_workspace_mutation_helpers_cover_hit_and_miss_branches() {
        let dir = tempfile::tempdir().expect("temp config");
        let mut store = WorkspaceStore::load(dir.path());
        let ws = store
            .create("Alpha", Some("#112233".into()))
            .expect("create");
        let missing_id = Uuid::new_v4();

        assert!(store.update_meta(missing_id, "X", None).is_err());
        store
            .update_meta(ws.id, "Beta", Some("   ".into()))
            .expect("update meta");
        assert_eq!(store.get(ws.id).unwrap().name, "Beta");
        assert!(store.get(ws.id).unwrap().color.is_none());

        let g = store.add_group(ws.id, "Old").expect("add group");
        assert!(
            store
                .rename_group(ws.id, &g.id, "New")
                .expect("rename group")
        );
        assert!(
            !store
                .rename_group(ws.id, "missing", "X")
                .expect("rename miss")
        );
        assert_eq!(
            store
                .toggle_group_collapsed(ws.id, "missing")
                .expect("toggle miss"),
            None
        );
        assert!(!store.delete_group(ws.id, "missing").expect("delete miss"));

        let repo_path = PathBuf::from(r"D:\repos\demo");
        store
            .upsert_repo(
                ws.id,
                RepoEntry {
                    path: repo_path.clone(),
                    alias: None,
                    pinned: false,
                    group_id: None,
                    remote_url_hint: None,
                    last_opened: None,
                },
            )
            .expect("upsert");
        assert_eq!(
            store.toggle_repo_pin(ws.id, &repo_path).expect("pin"),
            Some(true)
        );
        assert_eq!(
            store
                .toggle_repo_pin(ws.id, Path::new(r"D:\repos\missing"))
                .expect("pin miss"),
            None
        );
        assert!(
            store
                .update_repo_meta(
                    ws.id,
                    &repo_path,
                    Some("Demo".into()),
                    Some("  ".into()),
                    Some("https://example.com/demo.git".into()),
                )
                .expect("update repo meta")
        );
        let reloaded_ws = WorkspaceStore::load(dir.path());
        let saved_repo = &reloaded_ws.get(ws.id).unwrap().repos[0];
        assert_eq!(saved_repo.alias.as_deref(), Some("Demo"));
        assert!(saved_repo.group_id.is_none());
        assert_eq!(
            saved_repo.remote_url_hint.as_deref(),
            Some("https://example.com/demo.git")
        );
        assert!(saved_repo.pinned);
        assert!(
            !store
                .update_repo_meta(ws.id, Path::new(r"D:\repos\missing"), None, None, None,)
                .expect("update repo miss")
        );

        assert!(!store.move_repo(ws.id, 0, 0).expect("move noop"));
        assert!(!store.move_repo(ws.id, 0, 5).expect("move oob"));
        assert!(store.remove_repo(ws.id, &repo_path).expect("remove repo"));
        assert!(!store.remove_repo(ws.id, &repo_path).expect("remove miss"));

        // Direct non-`workspaces` dir uses `<dir>/<id>.json`.
        let flat = WorkspaceStore::load_from_dir(dir.path().join("flat"));
        assert!(flat.list().is_empty());
        let mut flat = flat;
        let ws2 = flat.create("Flat", None).expect("flat create");
        assert!(
            dir.path()
                .join("flat")
                .join(format!("{}.json", ws2.id))
                .is_file()
        );
    }
}
