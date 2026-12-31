//! Pure-Rust Windows resource compiler (zero external tools: no rc.exe / windres.exe required).
//! Embeds BarVitals.ico (RT_ICON + RT_GROUP_ICON), VS_VERSION_INFO (RT_VERSION),
//! and a Windows 11 Per-Monitor V2 + asInvoker application manifest (RT_MANIFEST).
//!
//! - On MSVC targets: emits a standard binary `.res` file handled natively by `link.exe`.
//! - On GNU targets: emits a standard COFF `.o` file with `.rsrc` section and `ADDR32NB` relocations.

use std::env;
use std::fs;
use std::path::PathBuf;

const RT_ICON: u16 = 3;
const RT_GROUP_ICON: u16 = 14;
const RT_VERSION: u16 = 16;
const RT_MANIFEST: u16 = 24;
const LANG_EN_US: u16 = 0x0409;

struct ResEntry {
    type_id: u16,
    name_id: u16,
    lang_id: u16,
    data: Vec<u8>,
}

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed=assets/BarVitals.ico");
    println!("cargo:rerun-if-changed=Cargo.toml");

    if env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows") {
        return;
    }

    let manifest_dir = PathBuf::from(env::var("CARGO_MANIFEST_DIR").unwrap());
    let out_dir = PathBuf::from(env::var("OUT_DIR").unwrap());
    let version = env::var("CARGO_PKG_VERSION").unwrap_or_else(|_| "2.1.0".to_string());
    let ico_bytes = fs::read(manifest_dir.join("assets/BarVitals.ico"))
        .expect("assets/BarVitals.ico is missing");

    let mut entries = Vec::new();
    add_ico_resources(&ico_bytes, &mut entries);
    entries.push(ResEntry {
        type_id: RT_VERSION,
        name_id: 1,
        lang_id: LANG_EN_US,
        data: build_version_info(&version),
    });
    entries.push(ResEntry {
        type_id: RT_MANIFEST,
        name_id: 1,
        lang_id: LANG_EN_US,
        data: build_manifest(&version).into_bytes(),
    });

    // Sort by (type_id, name_id, lang_id) as required by PE resource directory specification
    entries.sort_by_key(|e| (e.type_id, e.name_id, e.lang_id));

    let target_env = env::var("CARGO_CFG_TARGET_ENV").unwrap_or_default();
    let target_arch = env::var("CARGO_CFG_TARGET_ARCH").unwrap_or_else(|_| "x86_64".to_string());

    if target_env == "msvc" {
        let res_path = out_dir.join("barvitals.res");
        let res_bytes = build_res_file(&entries);
        fs::write(&res_path, res_bytes).expect("failed to write barvitals.res");
        println!("cargo:rustc-link-arg-bin=BarVitals={}", res_path.display());
    } else {
        let obj_path = out_dir.join("barvitals_res.o");
        let obj_bytes = build_coff_rsrc(&entries, &target_arch);
        fs::write(&obj_path, obj_bytes).expect("failed to write barvitals_res.o");
        println!("cargo:rustc-link-arg-bin=BarVitals={}", obj_path.display());
    }
}

fn read_u16(b: &[u8], off: usize) -> u16 {
    u16::from_le_bytes([b[off], b[off + 1]])
}

fn read_u32(b: &[u8], off: usize) -> u32 {
    u32::from_le_bytes([b[off], b[off + 1], b[off + 2], b[off + 3]])
}

fn add_ico_resources(ico: &[u8], out: &mut Vec<ResEntry>) {
    assert!(ico.len() >= 6, "invalid ICO file");
    assert_eq!(read_u16(ico, 0), 0, "invalid ICO reserved");
    assert_eq!(read_u16(ico, 2), 1, "not an ICO resource");
    let count = read_u16(ico, 4) as usize;
    assert!(ico.len() >= 6 + count * 16, "truncated ICO directory");

    let mut grp = Vec::with_capacity(6 + count * 14);
    grp.extend_from_slice(&0u16.to_le_bytes());
    grp.extend_from_slice(&1u16.to_le_bytes());
    grp.extend_from_slice(&(count as u16).to_le_bytes());

    for i in 0..count {
        let dir = 6 + i * 16;
        let size = read_u32(ico, dir + 8) as usize;
        let off = read_u32(ico, dir + 12) as usize;
        assert!(off + size <= ico.len(), "ICO image out of bounds");

        let icon_id = (i + 1) as u16;
        // GRPICONDIRENTRY = first 12 bytes of ICONDIRENTRY + u16 resource ID
        grp.extend_from_slice(&ico[dir..dir + 12]);
        grp.extend_from_slice(&icon_id.to_le_bytes());

        out.push(ResEntry {
            type_id: RT_ICON,
            name_id: icon_id,
            lang_id: LANG_EN_US,
            data: ico[off..off + size].to_vec(),
        });
    }

    out.push(ResEntry {
        type_id: RT_GROUP_ICON,
        name_id: 1,
        lang_id: LANG_EN_US,
        data: grp,
    });
}

fn pad4(buf: &mut Vec<u8>) {
    while buf.len() % 4 != 0 {
        buf.push(0);
    }
}

fn push_utf16_nul(buf: &mut Vec<u8>, s: &str) -> u16 {
    let mut count = 0u16;
    for unit in s.encode_utf16() {
        buf.extend_from_slice(&unit.to_le_bytes());
        count += 1;
    }
    buf.extend_from_slice(&0u16.to_le_bytes());
    count + 1
}

fn build_string_entry(key: &str, value: &str) -> Vec<u8> {
    let mut b = Vec::new();
    b.extend_from_slice(&0u16.to_le_bytes()); // wLength placeholder
    b.extend_from_slice(&0u16.to_le_bytes()); // wValueLength placeholder
    b.extend_from_slice(&1u16.to_le_bytes()); // wType = text
    push_utf16_nul(&mut b, key);
    pad4(&mut b);
    let val_units = push_utf16_nul(&mut b, value);
    let total_len = b.len() as u16;
    b[0..2].copy_from_slice(&total_len.to_le_bytes());
    b[2..4].copy_from_slice(&val_units.to_le_bytes());
    b
}

fn build_version_info(version: &str) -> Vec<u8> {
    let mut nums = [0u16; 4];
    for (i, part) in version.split('.').take(4).enumerate() {
        let digits: String = part.chars().take_while(|c| c.is_ascii_digit()).collect();
        nums[i] = digits.parse::<u16>().unwrap_or(0);
    }
    let ver_dotted = format!("{}.{}.{}.{}", nums[0], nums[1], nums[2], nums[3]);

    // 1. StringTable ("040904B0" = EN-US, Unicode)
    let pairs = [
        ("CompanyName", "elnaanah"),
        ("FileDescription", "BarVitals — Native Windows 11 Taskbar System Monitor"),
        ("FileVersion", ver_dotted.as_str()),
        ("InternalName", "BarVitals"),
        ("LegalCopyright", "Copyright (c) 2026 elnaanah (MIT License)"),
        ("OriginalFilename", "BarVitals.exe"),
        ("ProductName", "BarVitals"),
        ("ProductVersion", version),
        ("Comments", "https://github.com/elnaanah/BarVitals"),
    ];
    let mut st = Vec::new();
    st.extend_from_slice(&0u16.to_le_bytes());
    st.extend_from_slice(&0u16.to_le_bytes());
    st.extend_from_slice(&1u16.to_le_bytes());
    push_utf16_nul(&mut st, "040904B0");
    pad4(&mut st);
    for (i, (k, v)) in pairs.iter().enumerate() {
        if i > 0 {
            pad4(&mut st);
        }
        st.extend_from_slice(&build_string_entry(k, v));
    }
    let st_len = st.len() as u16;
    st[0..2].copy_from_slice(&st_len.to_le_bytes());

    // 2. StringFileInfo
    let mut sfi = Vec::new();
    sfi.extend_from_slice(&0u16.to_le_bytes());
    sfi.extend_from_slice(&0u16.to_le_bytes());
    sfi.extend_from_slice(&1u16.to_le_bytes());
    push_utf16_nul(&mut sfi, "StringFileInfo");
    pad4(&mut sfi);
    sfi.extend_from_slice(&st);
    let sfi_len = sfi.len() as u16;
    sfi[0..2].copy_from_slice(&sfi_len.to_le_bytes());

    // 3. Var ("Translation")
    let mut var = Vec::new();
    var.extend_from_slice(&0u16.to_le_bytes());
    var.extend_from_slice(&4u16.to_le_bytes()); // wValueLength = 4 bytes
    var.extend_from_slice(&0u16.to_le_bytes()); // wType = binary
    push_utf16_nul(&mut var, "Translation");
    pad4(&mut var);
    var.extend_from_slice(&0x0409u16.to_le_bytes()); // EN-US
    var.extend_from_slice(&0x04B0u16.to_le_bytes()); // Unicode (1200)
    let var_len = var.len() as u16;
    var[0..2].copy_from_slice(&var_len.to_le_bytes());

    // 4. VarFileInfo
    let mut vfi = Vec::new();
    vfi.extend_from_slice(&0u16.to_le_bytes());
    vfi.extend_from_slice(&0u16.to_le_bytes());
    vfi.extend_from_slice(&1u16.to_le_bytes());
    push_utf16_nul(&mut vfi, "VarFileInfo");
    pad4(&mut vfi);
    vfi.extend_from_slice(&var);
    let vfi_len = vfi.len() as u16;
    vfi[0..2].copy_from_slice(&vfi_len.to_le_bytes());

    // 5. Root VS_VERSION_INFO
    let mut root = Vec::new();
    root.extend_from_slice(&0u16.to_le_bytes()); // wLength
    root.extend_from_slice(&52u16.to_le_bytes()); // wValueLength = sizeof(VS_FIXEDFILEINFO)
    root.extend_from_slice(&0u16.to_le_bytes()); // wType = binary
    push_utf16_nul(&mut root, "VS_VERSION_INFO");
    pad4(&mut root);

    let ver_ms = ((nums[0] as u32) << 16) | (nums[1] as u32);
    let ver_ls = ((nums[2] as u32) << 16) | (nums[3] as u32);
    let fixed: [u32; 13] = [
        0xFEEF_04BD, // dwSignature
        0x0001_0000, // dwStrucVersion
        ver_ms,      // dwFileVersionMS
        ver_ls,      // dwFileVersionLS
        ver_ms,      // dwProductVersionMS
        ver_ls,      // dwProductVersionLS
        0x0000_003F, // dwFileFlagsMask (VS_FFI_FILEFLAGSMASK)
        0x0000_0000, // dwFileFlags
        0x0004_0004, // dwFileOS (VOS_NT_WINDOWS32)
        0x0000_0001, // dwFileType (VFT_APP)
        0x0000_0000, // dwFileSubtype
        0x0000_0000, // dwFileDateMS
        0x0000_0000, // dwFileDateLS
    ];
    for w in fixed {
        root.extend_from_slice(&w.to_le_bytes());
    }
    pad4(&mut root);
    root.extend_from_slice(&sfi);
    pad4(&mut root);
    root.extend_from_slice(&vfi);

    let root_len = root.len() as u16;
    root[0..2].copy_from_slice(&root_len.to_le_bytes());
    root
}

fn build_manifest(version: &str) -> String {
    let mut nums = [0u16; 4];
    for (i, part) in version.split('.').take(4).enumerate() {
        let digits: String = part.chars().take_while(|c| c.is_ascii_digit()).collect();
        nums[i] = digits.parse::<u16>().unwrap_or(0);
    }
    format!(
        r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<assembly xmlns="urn:schemas-microsoft-com:asm.v1" manifestVersion="1.0">
  <assemblyIdentity version="{}.{}.{}.{}" processorArchitecture="*" name="elnaanah.BarVitals" type="win32"/>
  <description>BarVitals — Native Windows 11 Taskbar System Monitor</description>
  <trustInfo xmlns="urn:schemas-microsoft-com:asm.v3">
    <security>
      <requestedPrivileges>
        <requestedExecutionLevel level="asInvoker" uiAccess="false"/>
      </requestedPrivileges>
    </security>
  </trustInfo>
  <compatibility xmlns="urn:schemas-microsoft-com:compatibility.v1">
    <application>
      <supportedOS Id="{{8e0f7a12-bfb3-4fe8-b9a5-48fd50a15a9a}}"/>
    </application>
  </compatibility>
  <application xmlns="urn:schemas-microsoft-com:asm.v3">
    <windowsSettings>
      <dpiAwareness xmlns="http://schemas.microsoft.com/SMI/2016/WindowsSettings">PerMonitorV2</dpiAwareness>
      <dpiAware xmlns="http://schemas.microsoft.com/SMI/2005/WindowsSettings">true/pm</dpiAware>
      <longPathAware xmlns="http://schemas.microsoft.com/SMI/2016/WindowsSettings">true</longPathAware>
    </windowsSettings>
  </application>
</assembly>
"#,
        nums[0], nums[1], nums[2], nums[3]
    )
}

/// Emits a standard Windows binary `.res` file (used by MSVC `link.exe`).
fn build_res_file(entries: &[ResEntry]) -> Vec<u8> {
    let mut out = Vec::new();
    // 32-byte empty RES header
    out.extend_from_slice(&0u32.to_le_bytes()); // DataSize = 0
    out.extend_from_slice(&32u32.to_le_bytes()); // HeaderSize = 32
    out.extend_from_slice(&0xFFFFu16.to_le_bytes());
    out.extend_from_slice(&0u16.to_le_bytes());
    out.extend_from_slice(&0xFFFFu16.to_le_bytes());
    out.extend_from_slice(&0u16.to_le_bytes());
    out.extend_from_slice(&[0u8; 16]);

    for e in entries {
        out.extend_from_slice(&(e.data.len() as u32).to_le_bytes()); // DataSize
        out.extend_from_slice(&32u32.to_le_bytes()); // HeaderSize
        out.extend_from_slice(&0xFFFFu16.to_le_bytes());
        out.extend_from_slice(&e.type_id.to_le_bytes());
        out.extend_from_slice(&0xFFFFu16.to_le_bytes());
        out.extend_from_slice(&e.name_id.to_le_bytes());
        out.extend_from_slice(&0u32.to_le_bytes()); // DataVersion
        out.extend_from_slice(&0x0030u16.to_le_bytes()); // MemoryFlags: MOVEABLE | PURE
        out.extend_from_slice(&e.lang_id.to_le_bytes());
        out.extend_from_slice(&0u32.to_le_bytes()); // Version
        out.extend_from_slice(&0u32.to_le_bytes()); // Characteristics
        out.extend_from_slice(&e.data);
        pad4(&mut out);
    }
    out
}

/// Emits a standard PE/COFF `.o` object file containing a `.rsrc` section with
/// `ADDR32NB` relocations (used by GNU `ld.exe` / `lld`).
fn build_coff_rsrc(entries: &[ResEntry], arch: &str) -> Vec<u8> {
    // Group sorted entries into: type_id -> Vec<(name_id, Vec<(lang_id, entry_idx)>)>
    let mut types: Vec<(u16, Vec<(u16, Vec<(u16, usize)>)>)> = Vec::new();
    for (idx, e) in entries.iter().enumerate() {
        if types.last().map(|t| t.0) != Some(e.type_id) {
            types.push((e.type_id, Vec::new()));
        }
        let names = &mut types.last_mut().unwrap().1;
        if names.last().map(|n| n.0) != Some(e.name_id) {
            names.push((e.name_id, Vec::new()));
        }
        names.last_mut().unwrap().1.push((e.lang_id, idx));
    }

    // Compute exact offsets within `.rsrc`:
    //   [Root dir] [Type dirs...] [Name dirs...] [Data entries...] [Raw data blobs...]
    let dir_size = |n: usize| 16 + n * 8;

    let mut cursor = dir_size(types.len());
    let mut type_dir_offs = Vec::with_capacity(types.len());
    for (_, names) in &types {
        type_dir_offs.push(cursor);
        cursor += dir_size(names.len());
    }

    let mut name_dir_offs = Vec::new();
    for (_, names) in &types {
        let mut offs = Vec::with_capacity(names.len());
        for (_, langs) in names {
            offs.push(cursor);
            cursor += dir_size(langs.len());
        }
        name_dir_offs.push(offs);
    }

    let data_entries_start = cursor;
    cursor += entries.len() * 16;
    // Align data blobs to 8 bytes
    cursor = (cursor + 7) & !7;

    let mut data_blob_offs = vec![0usize; entries.len()];
    for (i, e) in entries.iter().enumerate() {
        data_blob_offs[i] = cursor;
        cursor += (e.data.len() + 7) & !7;
    }

    let mut rsrc = Vec::with_capacity(cursor);
    let write_dir_hdr = |buf: &mut Vec<u8>, id_count: usize| {
        buf.extend_from_slice(&0u32.to_le_bytes()); // Characteristics
        buf.extend_from_slice(&0u32.to_le_bytes()); // TimeDateStamp
        buf.extend_from_slice(&0u16.to_le_bytes()); // MajorVersion
        buf.extend_from_slice(&0u16.to_le_bytes()); // MinorVersion
        buf.extend_from_slice(&0u16.to_le_bytes()); // NumberOfNamedEntries
        buf.extend_from_slice(&(id_count as u16).to_le_bytes()); // NumberOfIdEntries
    };

    // Level 1: Root directory (Types)
    write_dir_hdr(&mut rsrc, types.len());
    for (ti, (type_id, _)) in types.iter().enumerate() {
        rsrc.extend_from_slice(&(*type_id as u32).to_le_bytes());
        rsrc.extend_from_slice(&(0x8000_0000u32 | type_dir_offs[ti] as u32).to_le_bytes());
    }

    // Level 2: Per-type directories (Name IDs)
    for (ti, (_, names)) in types.iter().enumerate() {
        assert_eq!(rsrc.len(), type_dir_offs[ti]);
        write_dir_hdr(&mut rsrc, names.len());
        for (ni, (name_id, _)) in names.iter().enumerate() {
            rsrc.extend_from_slice(&(*name_id as u32).to_le_bytes());
            rsrc.extend_from_slice(&(0x8000_0000u32 | name_dir_offs[ti][ni] as u32).to_le_bytes());
        }
    }

    // Level 3: Per-name directories (Languages -> IMAGE_RESOURCE_DATA_ENTRY)
    for (ti, (_, names)) in types.iter().enumerate() {
        for (ni, (_, langs)) in names.iter().enumerate() {
            assert_eq!(rsrc.len(), name_dir_offs[ti][ni]);
            write_dir_hdr(&mut rsrc, langs.len());
            for &(lang_id, entry_idx) in langs {
                let data_entry_off = (data_entries_start + entry_idx * 16) as u32;
                rsrc.extend_from_slice(&(lang_id as u32).to_le_bytes());
                rsrc.extend_from_slice(&data_entry_off.to_le_bytes());
            }
        }
    }

    // IMAGE_RESOURCE_DATA_ENTRY table + collect relocations
    assert_eq!(rsrc.len(), data_entries_start);
    let mut reloc_vaddrs = Vec::with_capacity(entries.len());
    for (i, e) in entries.iter().enumerate() {
        reloc_vaddrs.push(rsrc.len() as u32);
        rsrc.extend_from_slice(&(data_blob_offs[i] as u32).to_le_bytes()); // OffsetToData (addend for ADDR32NB)
        rsrc.extend_from_slice(&(e.data.len() as u32).to_le_bytes()); // Size
        rsrc.extend_from_slice(&0u32.to_le_bytes()); // CodePage
        rsrc.extend_from_slice(&0u32.to_le_bytes()); // Reserved
    }

    while rsrc.len() % 8 != 0 {
        rsrc.push(0);
    }

    // Raw resource data blobs
    for (i, e) in entries.iter().enumerate() {
        assert_eq!(rsrc.len(), data_blob_offs[i]);
        rsrc.extend_from_slice(&e.data);
        while rsrc.len() % 8 != 0 {
            rsrc.push(0);
        }
    }

    // Assemble COFF object file
    let (machine, reloc_type): (u16, u16) = match arch {
        "x86_64" => (0x8664, 0x0003),  // IMAGE_FILE_MACHINE_AMD64, IMAGE_REL_AMD64_ADDR32NB
        "aarch64" => (0xAA64, 0x0002), // IMAGE_FILE_MACHINE_ARM64, IMAGE_REL_ARM64_ADDR32NB
        "x86" => (0x014C, 0x0007),     // IMAGE_FILE_MACHINE_I386,  IMAGE_REL_I386_DIR32NB
        _ => (0x8664, 0x0003),
    };

    let raw_data_ptr = 20u32 + 40u32;
    let reloc_ptr = raw_data_ptr + rsrc.len() as u32;
    let symtab_ptr = reloc_ptr + (reloc_vaddrs.len() as u32) * 10;

    let mut coff = Vec::with_capacity(symtab_ptr as usize + 18 + 4);

    // COFF File Header (20 bytes)
    coff.extend_from_slice(&machine.to_le_bytes());
    coff.extend_from_slice(&1u16.to_le_bytes()); // NumberOfSections
    coff.extend_from_slice(&0u32.to_le_bytes()); // TimeDateStamp
    coff.extend_from_slice(&symtab_ptr.to_le_bytes());
    coff.extend_from_slice(&1u32.to_le_bytes()); // NumberOfSymbols
    coff.extend_from_slice(&0u16.to_le_bytes()); // SizeOfOptionalHeader
    coff.extend_from_slice(&0u16.to_le_bytes()); // Characteristics

    // Section Header ".rsrc" (40 bytes)
    coff.extend_from_slice(b".rsrc\0\0\0");
    coff.extend_from_slice(&0u32.to_le_bytes()); // VirtualSize
    coff.extend_from_slice(&0u32.to_le_bytes()); // VirtualAddress
    coff.extend_from_slice(&(rsrc.len() as u32).to_le_bytes()); // SizeOfRawData
    coff.extend_from_slice(&raw_data_ptr.to_le_bytes()); // PointerToRawData
    coff.extend_from_slice(&reloc_ptr.to_le_bytes()); // PointerToRelocations
    coff.extend_from_slice(&0u32.to_le_bytes()); // PointerToLinenumbers
    coff.extend_from_slice(&(reloc_vaddrs.len() as u16).to_le_bytes()); // NumberOfRelocations
    coff.extend_from_slice(&0u16.to_le_bytes()); // NumberOfLinenumbers
    coff.extend_from_slice(&0x4000_0040u32.to_le_bytes()); // IMAGE_SCN_CNT_INITIALIZED_DATA | IMAGE_SCN_MEM_READ

    // Section raw data
    coff.extend_from_slice(&rsrc);

    // Relocations (10 bytes each)
    for vaddr in reloc_vaddrs {
        coff.extend_from_slice(&vaddr.to_le_bytes()); // VirtualAddress
        coff.extend_from_slice(&0u32.to_le_bytes()); // SymbolTableIndex (".rsrc")
        coff.extend_from_slice(&reloc_type.to_le_bytes()); // Type
    }

    // Symbol Table (1 symbol, 18 bytes): ".rsrc" static section symbol
    coff.extend_from_slice(b".rsrc\0\0\0");
    coff.extend_from_slice(&0u32.to_le_bytes()); // Value
    coff.extend_from_slice(&1i16.to_le_bytes()); // SectionNumber (1-based)
    coff.extend_from_slice(&0u16.to_le_bytes()); // Type
    coff.push(3); // IMAGE_SYM_CLASS_STATIC
    coff.push(0); // NumberOfAuxSymbols

    // Empty String Table (4-byte length = 4)
    coff.extend_from_slice(&4u32.to_le_bytes());

    coff
}
