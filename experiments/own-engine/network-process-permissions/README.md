# What each permission of the network process opens up

Throwaway probe for [What do the network process's extra Windows permissions open up?](https://github.com/Niithursan/RustBrowser/issues/193), 2026-12-21. Never merged. Results: `docs/research/engine-network-process-permissions.md` on this branch.

`netperms.exe` starts `probe.exe` in new containers named `RustBrowser.NetPerms.*` with chosen permissions, asks it questions and groups the answers. It needs no administrator rights, changes no setting and deletes its containers. `src/win.rs` is `page-bridge/src/windows.rs` from `main` at `f244068` with a settable container name and permissions.

```bash
cargo build --release
target/release/netperms.exe fetch before revoked.badssl.com example.com --leftovers --sets=net+reg+id+pol
target/release/netperms.exe ask secrets        # or identity, accounts, signin, broker, other
target/release/netperms.exe compare services   # or objects, pipes, wnf, rpc, keys, paths
target/release/netperms.exe clean              # containers of a run that was interrupted
```

- Permissions: `net` is `internetClient`, `reg` is `registryRead`, `id` is `lpacIdentityServices`, `pol` is `lpacEnterprisePolicyChangeNotifications`; `outside` runs without a container.
- `--delete-first` deletes the container while the process is paused; `--loose` leaves Win32k and child processes on.
