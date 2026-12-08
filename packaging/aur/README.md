# AUR package

`sajilo-bin` repackages the Linux tarball from GitHub Releases.

## Publish a new version

1. Wait for the release workflow to attach `Sajilo-vX.Y.Z-linux-x64.tar.gz`.
2. In `PKGBUILD`, set `pkgver`, reset `pkgrel=1` and update the first
   `sha256sums` entry (`updpkgsums` on Arch does this).
3. Regenerate `.SRCINFO` with `makepkg --printsrcinfo > .SRCINFO`.
4. Test with `makepkg -si` in a clean Arch install or container.
5. Copy `PKGBUILD`, `.SRCINFO`, `sajilo.desktop` and `sajilo.png` into the AUR
   repo (`ssh://aur@aur.archlinux.org/sajilo-bin.git`), commit and push.

The first push to that URL creates the package; it needs an AUR account with
an SSH key.
