//! C# methods as starts of traces.

use super::{Il2CppRoot, XREF_DATA, XREF_ROOTS};
use anyhow::{Context, Result};
use merge_metadata_v24::{CodeRegistrationBuilder, Metadata, get_str, offset_len};
use std::collections::{HashMap, HashSet};
use std::mem::transmute;

impl Il2CppRoot {
    fn get(
        token: u32,
        image_name: &str,
        code_registration: &CodeRegistrationBuilder,
    ) -> Result<Self> {
        let rid = 0x00FFFFFF & token;
        let module = code_registration
            .find_module(image_name)
            .context("could not find module for xref trace")?;
        let method_pointer = unsafe {
            let ptr = module.methodPointers.add(rid as usize - 1);
            if ptr.is_null() {
                None
            } else {
                Some(transmute(ptr.read()))
            }
        };
        let invoker = unsafe {
            let invoker_idx = module.invokerIndices.add(rid as usize - 1).read();
            if invoker_idx != -1 {
                Some(transmute(
                    code_registration.invoker_pointers[invoker_idx as usize],
                ))
            } else {
                None
            }
        };

        Ok(Self {
            method_pointer,
            invoker,
        })
    }
}

/// Look up the C# methods that traces start at. Before this, only traces from
/// exported symbols work.
pub fn initialize_roots(
    metadata: &Metadata,
    code_registration: &CodeRegistrationBuilder,
) -> Result<()> {
    let mut required_roots = HashSet::new();
    for trace in &XREF_DATA.traces {
        if trace.start.starts_with("il2cpp:") || trace.start.starts_with("invoker:") {
            let parts: Vec<&str> = trace.start.split(':').collect();
            let namespace = parts[1];
            let class = parts[2];
            let method_name = parts[3];
            required_roots.insert((namespace, class, method_name));
        }
    }

    let mut roots = HashMap::new();
    for image in &metadata.images {
        let image_name = get_str(&metadata.string, image.nameIndex as usize)?;
        let type_defs_range = offset_len(image.typeStart, image.typeCount as i32);
        for type_def in &metadata.type_definitions[type_defs_range] {
            let method_range = offset_len(type_def.methodStart, type_def.method_count as i32);
            let namespace = get_str(&metadata.string, type_def.namespaceIndex as usize)?;
            let class = get_str(&metadata.string, type_def.nameIndex as usize)?;
            for method in &metadata.methods[method_range] {
                let method_name = get_str(&metadata.string, method.nameIndex as usize)?;
                if required_roots
                    .take(&(namespace, class, method_name))
                    .is_some()
                {
                    let root = Il2CppRoot::get(method.token, image_name, code_registration)?;
                    roots.insert(
                        (
                            namespace.to_string(),
                            class.to_string(),
                            method_name.to_string(),
                        ),
                        root,
                    );
                }
            }
        }
    }

    XREF_ROOTS.set(roots).unwrap();

    Ok(())
}
