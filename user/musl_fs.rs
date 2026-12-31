use std::fs;
use std::os::unix::fs::MetadataExt;

fn main() {
    let mut entries: Vec<String> = Vec::new();
    match fs::read_dir("/ext4") {
        Ok(reader) => {
            for item in reader {
                match item {
                    Ok(dir_entry) => {
                        let name = dir_entry.file_name().to_string_lossy().into_owned();
                        println!("raw entry {:?}", name);
                        entries.push(name);
                    }
                    Err(error) => println!("dir entry err {:?}", error),
                }
            }
        }
        Err(error) => {
            println!("readdir failed: {}", error);
            std::process::exit(1);
        }
    }
    println!("ext4 entries: {}", entries.len());
    for name in &entries {
        println!("entry {}", name);
    }
    let meta = fs::metadata("/ext4/TEST.TXT").unwrap();
    println!("meta mode {:o} size {}", meta.mode(), meta.len());
    fs::create_dir("/ext4/DIRTEST").unwrap();
    fs::write("/ext4/DIRTEST/inner.txt", b"inner data").unwrap();
    let inner = fs::read_to_string("/ext4/DIRTEST/inner.txt").unwrap();
    assert_eq!(inner, "inner data");
    fs::copy("/ext4/TEST.TXT", "/ext4/COPY.TXT").unwrap();
    let text = fs::read_to_string("/ext4/COPY.TXT").unwrap();
    assert!(text.starts_with("hello from ext4"), "bad copy: {}", text);
    fs::remove_file("/ext4/DIRTEST/inner.txt").unwrap();
    fs::remove_dir("/ext4/DIRTEST").unwrap();
    fs::rename("/ext4/COPY.TXT", "/ext4/MOVED.TXT").unwrap();
    let moved = fs::read_to_string("/ext4/MOVED.TXT").unwrap();
    assert!(moved.starts_with("hello from ext4"));
    assert!(!fs::metadata("/ext4/COPY.TXT").is_ok());
    println!("fs ok");
    std::process::exit(6);
}
