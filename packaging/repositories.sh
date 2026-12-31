#!/usr/bin/env bash
# Build repositories from the verified DEBs and RPMs of a single jobctl release.
set -euo pipefail
: "${SIGNING_KEY:?Set SIGNING_KEY to the package signing fingerprint}"
: "${REPO_URL:?Set REPO_URL to the HTTPS base URL}"
[[ $REPO_URL == https://* && $REPO_URL != */ ]]
export LC_ALL=C
src=$(realpath "$1")
mkdir "$2"
out=$(realpath "$2")
debs=("$src"/jobctl_*.deb)
rpms=("$src"/jobctl-*.rpm)
[[ ${#debs[@]} == 2 && ${#rpms[@]} == 2 ]]
(
  cd "$src"
  # Never sign a package unless it is explicitly listed in this release.
  for file in "${debs[@]}" "${rpms[@]}"; do
    awk -v file="${file##*/}" '$2 == file' SHA256SUMS | sha256sum --check -
  done
)

gpg --batch --armor --export "$SIGNING_KEY" > "$out/jobctl.asc"
test -s "$out/jobctl.asc"
echo '<a href="https://docs.jobctl.systems/install">Install jobctl on Linux</a>' > "$out/index.html"
mkdir "$out/apt" "$out/rpm"
cp "${debs[@]}" "$out/apt/"
(
  cd "$out/apt"
  apt-ftparchive packages . > Packages
  gzip -kn Packages
  apt-ftparchive -o APT::FTPArchive::Release::Origin=jobctl release . > ../Release
  mv ../Release .
  gpg --batch -u "$SIGNING_KEY" --clearsign -o InRelease Release
  gpg --batch -u "$SIGNING_KEY" --armor --detach-sign -o Release.gpg Release
)
for file in "${rpms[@]}"; do
  arch=$(rpm -qp --qf '%{ARCH}' "$file")
  [[ $arch == x86_64 || $arch == aarch64 ]]
  repo="$out/rpm/$arch"
  mkdir "$repo"
  cp "$file" "$repo/"
  rpmsign --define "__gpg /usr/bin/gpg" --define "_gpg_name $SIGNING_KEY" \
    --define "_gpg_digest_algo sha256" --addsign "$repo"/*.rpm
  createrepo_c "$repo"
  gpg --batch -u "$SIGNING_KEY" --armor --detach-sign "$repo/repodata/repomd.xml"
done
cat > "$out/jobctl.repo" <<REPO
[jobctl]
name=jobctl
baseurl=$REPO_URL/rpm/\$basearch/
enabled=1
includepkgs=jobctl
gpgcheck=1
repo_gpgcheck=1
gpgkey=file:///etc/pki/rpm-gpg/jobctl.asc
REPO
