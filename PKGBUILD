# Maintainer: dhimas <dhimas@akupew.sbs>
pkgname=ruclick
pkgver=0.1.0
pkgrel=1
pkgdesc="Lightweight native Linux CLI autoclicker using uinput"
arch=('x86_64')
url="https://github.com/inipew/ruclick"
license=('MIT')
makedepends=('cargo')
source=()
sha256sums=()

prepare() {
  cd "$startdir"
  export RUSTUP_TOOLCHAIN=stable
  cargo fetch --locked --target "$(rustc -vV | sed -n 's/host: //p')"
}

build() {
  cd "$startdir"
  export RUSTUP_TOOLCHAIN=stable
  export CARGO_TARGET_DIR=target
  cargo build --frozen --release
}

check() {
  cd "$startdir"
  export RUSTUP_TOOLCHAIN=stable
  cargo test --frozen
}

package() {
  cd "$startdir"
  install -Dm0755 -t "$pkgdir/usr/bin/" "target/release/$pkgname"
  install -Dm644 LICENSE "$pkgdir/usr/share/licenses/$pkgname/LICENSE"
  install -Dm644 README.md "$pkgdir/usr/share/doc/$pkgname/README.md"
}
