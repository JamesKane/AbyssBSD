// SPDX-License-Identifier: BSD-2-Clause
//! The loaded files and the modules in them, by the ids `kldstat` and `modstat` use
//! (FreeBSD's `linker_files` and `modules`). Ids count up and are not used again.

use alloc::vec::Vec;

/// A module in a loaded file.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Module {
    pub id: i32,
    /// FreeBSD's name for it, in the kernel's memory: it outlives the file.
    pub name: &'static str,
    /// `MODULE_VERSION`.
    pub version: i32,
}

/// A loaded file. `T` is what the kernel holds of it.
#[derive(Debug)]
pub struct File<T> {
    pub id: i32,
    /// The file's base name: `name.ko`.
    pub name: Vec<u8>,
    /// Where it was loaded from.
    pub path: Vec<u8>,
    pub modules: Vec<Module>,
    pub data: T,
}

/// The loaded files, in id order.
#[derive(Debug)]
pub struct Files<T> {
    files: Vec<File<T>>,
    next_file: i32,
    next_module: i32,
}

impl<T> Files<T> {
    /// An empty table whose first file and module ids are these (past what is built in).
    pub const fn new(first_file: i32, first_module: i32) -> Self {
        Self {
            files: Vec::new(),
            next_file: first_file,
            next_module: first_module,
        }
    }

    /// Adds a file holding one module, and returns its id. `None`: out of memory or of ids.
    pub fn add(
        &mut self,
        name: Vec<u8>,
        path: Vec<u8>,
        module: &'static str,
        version: i32,
        data: T,
    ) -> Option<i32> {
        let (id, next_file) = (self.next_file, self.next_file.checked_add(1)?);
        let next_module = self.next_module.checked_add(1)?;
        let mut modules = Vec::new();
        modules.try_reserve_exact(1).ok()?;
        modules.push(Module {
            id: self.next_module,
            name: module,
            version,
        });
        self.files.try_reserve(1).ok()?;
        self.files.push(File {
            id,
            name,
            path,
            modules,
            data,
        });
        self.next_file = next_file;
        self.next_module = next_module;
        Some(id)
    }

    /// Takes the file `id` out of the table.
    pub fn remove(&mut self, id: i32) -> Option<File<T>> {
        let at = self.files.iter().position(|f| f.id == id)?;
        Some(self.files.remove(at))
    }

    /// Puts back a file [`Files::remove`] took, at its place, after an unload that was refused.
    pub fn restore(&mut self, file: File<T>) {
        let at = self.files.partition_point(|f| f.id < file.id);
        self.files.insert(at, file);
    }

    pub fn file(&self, id: i32) -> Option<&File<T>> {
        self.files.iter().find(|f| f.id == id)
    }

    pub fn file_mut(&mut self, id: i32) -> Option<&mut File<T>> {
        self.files.iter_mut().find(|f| f.id == id)
    }

    /// The files, in id order.
    pub fn iter(&self) -> impl Iterator<Item = &File<T>> {
        self.files.iter()
    }

    /// The file whose base name is `name`, with or without its `.ko`.
    pub fn by_name(&self, name: &[u8]) -> Option<&File<T>> {
        self.files
            .iter()
            .find(|f| f.name == name || f.name.strip_suffix(b".ko") == Some(name))
    }

    /// The first file after file `id`.
    pub fn after(&self, id: i32) -> Option<&File<T>> {
        self.files.iter().find(|f| f.id > id)
    }

    /// The module `id`, with its file.
    pub fn module(&self, id: i32) -> Option<(&File<T>, &Module)> {
        self.modules().find(|(_, m)| m.id == id)
    }

    /// The module named `name`, with its file.
    pub fn module_by_name(&self, name: &[u8]) -> Option<(&File<T>, &Module)> {
        self.modules().find(|(_, m)| m.name.as_bytes() == name)
    }

    /// The first module after module `id`.
    pub fn module_after(&self, id: i32) -> Option<&Module> {
        self.modules()
            .map(|(_, m)| m)
            .filter(|m| m.id > id)
            .min_by_key(|m| m.id)
    }

    fn modules(&self) -> impl Iterator<Item = (&File<T>, &Module)> {
        self.files
            .iter()
            .flat_map(|f| f.modules.iter().map(move |m| (f, m)))
    }
}
