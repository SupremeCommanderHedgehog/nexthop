// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026-present Patrick S Connallon

//! Hot-reload must keep working however the config file is rewritten:
//! in place, by renaming a new file over it (how many editors and
//! config-management tools save), or after a brief absence.

mod common;

use common::*;
use std::net::UdpSocket;
use std::path::Path;
use std::time::Duration;

fn bind_dest() -> (UdpSocket, u16) {
    let sock = UdpSocket::bind("127.0.0.1:0").expect("bind dest");
    sock.set_read_timeout(Some(Duration::from_millis(500)))
        .unwrap();
    let port = sock.local_addr().unwrap().port();
    (sock, port)
}

fn write_for(path: &Path, source_port: u16, dest_port: u16) {
    write_config(
        path,
        &ConfigSpec::new(
            EndpointSpec::udp_server(source_port),
            vec![DestSpec::from_endpoint(EndpointSpec::udp_client(dest_port))],
        ),
    );
}

#[test]
fn hot_reload_survives_every_way_of_saving() {
    let source_port = ephemeral_udp_port();
    let dests: Vec<_> = (0..5).map(|_| bind_dest()).collect();
    let config_path = temp_config_path("file-replace");
    let staged = config_path.with_extension("toml.new");
    write_for(&config_path, source_port, dests[0].1);

    let _guard = ChildGuard {
        child: Some(spawn_relay(&config_path)),
        config: config_path.clone(),
    };
    std::thread::sleep(STARTUP_DELAY);

    let tx = UdpSocket::bind("127.0.0.1:0").expect("bind tx");
    let expect_at = |i: usize, label: &str| {
        let payload = format!("to-{i}");
        tx.send_to(payload.as_bytes(), format!("127.0.0.1:{source_port}"))
            .expect("send");
        udp_expect(&dests[i].0, payload.as_bytes(), label);
    };
    expect_at(0, "initial config");

    // Two renames in a row: a watch tied to the original file can
    // notice the first replacement and then go deaf.
    for i in [1, 2] {
        write_for(&staged, source_port, dests[i].1);
        std::fs::rename(&staged, &config_path).expect("rename over config");
        std::thread::sleep(HOT_RELOAD_DELAY);
        expect_at(i, &format!("after rename save {i}"));
    }

    write_for(&config_path, source_port, dests[3].1);
    std::thread::sleep(HOT_RELOAD_DELAY);
    expect_at(3, "after in-place save");

    // While the file is missing the relay keeps its current settings.
    std::fs::remove_file(&config_path).expect("remove config");
    std::thread::sleep(HOT_RELOAD_DELAY);
    expect_at(3, "while config is absent");
    write_for(&config_path, source_port, dests[4].1);
    std::thread::sleep(HOT_RELOAD_DELAY);
    expect_at(4, "after config reappears");
}
