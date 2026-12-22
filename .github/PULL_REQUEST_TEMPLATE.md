## Summary
Briefly describe what this PR changes and why.

## Type of Change
- [ ] Bug fix
- [ ] New feature
- [ ] UI / UX polish
- [ ] Security / safety improvement
- [ ] Documentation / CI

## Verification Checklist
- [ ] `npm run build` passes with zero TypeScript errors
- [ ] `cargo test --manifest-path src-tauri/Cargo.toml` passes
- [ ] `cargo clippy --manifest-path src-tauri/Cargo.toml --all-targets -- -D warnings` passes with zero warnings
- [ ] Tested on Dark Mode and Light Mode (if UI changed)
- [ ] Confirmed no secrets or large binary model weights are included

## Tested Platforms
- [ ] Windows
- [ ] macOS
- [ ] Linux (X11 / Wayland)
