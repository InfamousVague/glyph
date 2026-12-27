use super::{at, list, number, text, yes};
use crate::json::Json;
use crate::shared_files::platform::*;
use std::sync::LazyLock;
static DATA: LazyLock<Json> = LazyLock::new(|| Json::read(include_str!("../../../vectors/file_platform_v1.json")).unwrap());

#[test]
fn the_host_decides_which_file_services_are_available() {
    for row in list(at(&DATA, "access")) {
        let [client, bits, expected] = list(row) else { panic!() };
        let flag = |mask: i64| number(bits) & mask != 0;
        let services =
            files_services(FileSystemHost { client: text(client), web: flag(1), mac: flag(2), standalone: flag(4), browser_files: flag(8) });
        let seen = [
            services.pick,
            services.pictures,
            services.drop,
            services.open,
            services.saving != FileExport::Unavailable,
            services.share,
            services.share,
            services.reveal,
            services.photos,
            services.saving == FileExport::Browser,
            services.android,
        ];
        assert_eq!(seen.map(|v| if v { '1' } else { '0' }).into_iter().collect::<String>(), text(expected));
    }
}

#[test]
fn copies_keep_the_last_extension() {
    for row in list(at(&DATA, "saved")) {
        let [name, n, expected] = list(row) else { panic!() };
        assert_eq!(files_export_name(text(name), number(n)), text(expected));
    }
}

#[test]
fn opens_and_reveals_use_the_same_safe_arguments_as_the_device() {
    for row in list(at(&DATA, "open")) {
        let [system, path, reveal, uri, expected] = list(row) else { panic!() };
        let host = FileOpener {
            windows: number(system) == 1,
            linux: number(system) == 2,
            uri: text(uri),
            explorer: text(at(&DATA, "explorer")),
            powershell: text(at(&DATA, "powershell")),
        };
        let steps = files_launch(text(path), yes(reveal), host);
        assert_eq!(steps.len(), list(expected).len());
        for (step, want) in steps.iter().zip(list(expected)) {
            let [program, args] = list(want) else { panic!() };
            assert_eq!(step.program, text(program));
            assert_eq!(step.args, list(args).iter().map(text).collect::<Vec<_>>());
        }
    }
}
