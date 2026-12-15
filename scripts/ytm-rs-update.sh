#!/usr/bin/env bash
# Move ytm-rs-normandy to a newer upstream release and rebuild the package.
#
# Run from the normandy-shell checkout (the script refuses to run anywhere else):
#
#   bash scripts/ytm-rs-update.sh check           # is there a newer stable upstream tag?
#   bash scripts/ytm-rs-update.sh update [TAG]    # rebase the patches, re-export, rebuild
#   bash scripts/ytm-rs-update.sh export          # re-export the patches and refresh the checksums
#   bash scripts/ytm-rs-update.sh build           # only the makepkg step
#
# Options (anywhere on the line): --dry-run (update prints its steps and changes nothing),
# --no-build (update stops before makepkg; for tests).
#
# It works on the throwaway clone at scratch/ytm-rs (`YTM_SRC` overrides it) and on the package
# folder packaging/ytm-rs-normandy (`YTM_PKG` overrides it, used by the tests). It never installs,
# never pushes, and never runs a git command in the main repo.
set -eu

root=$PWD
src=${YTM_SRC:-scratch/ytm-rs}
pkg_dir=${YTM_PKG:-packaging/ytm-rs-normandy}
work=$root/scratch/ytm-rs-makepkg
pkg_url=https://github.com/grapedjuice/ytm-rs

DRY=0
NOBUILD=0

usage() {
    cat <<'EOF'
Usage: bash scripts/ytm-rs-update.sh [--dry-run] [--no-build] [SUBCOMMAND]

Subcommands:
  check            Fetch upstream tags, compare the packaged version with the newest stable one.
                   Exit 0 when they are equal, 10 when an update exists. This is the default.
  update [TAG]     Rebase the normandy branch onto TAG (default: the newest stable tag), re-export
                   the patches, set pkgver and the checksums, and build the package. Prints the
                   install command; it never installs anything.
  export           Re-export the patches from the tag the branch is based on and refresh pkgver
                   (pkgrel back to 1) and the checksums. Use it after resolving a rebase conflict.
  build            Build the package with makepkg and print the install command.

Options:
  --dry-run        update: print every step without changing anything.
  --no-build       update: stop before makepkg (for tests).
EOF
}

die() {
    echo "error: $*" >&2
    exit 1
}

[[ -f $pkg_dir/PKGBUILD ]] || die "run this from the normandy-shell root: there is no $pkg_dir/PKGBUILD here"
[[ -d $src/.git ]] || die "there is no git clone at $src (set YTM_SRC if it lives elsewhere)"

# The pkgver in the PKGBUILD.
packaged_version() {
    grep -m1 '^pkgver=' "$pkg_dir/PKGBUILD" | cut -d= -f2-
}

# The pkgrel in the PKGBUILD.
packaged_release() {
    grep -m1 '^pkgrel=' "$pkg_dir/PKGBUILD" | cut -d= -f2-
}

# The sha512sums=(...) block as written, to tell whether the patches changed.
sums_block() {
    sed -n '/^sha512sums=(/,/)$/p' "$pkg_dir/PKGBUILD"
}

# The newest stable upstream tag: vMAJOR.MINOR.PATCH, no nightlies, and none of the v2.0.* tags.
# Upstream released 0.3.4, then a joke 2.0.x series, then went back to 0.4.0; sort -V puts the
# 2.0.* tags above every 0.x, so they have to be left out.
newest_tag() {
    git -C "$src" tag --list \
        | grep -E '^v[0-9]+\.[0-9]+\.[0-9]+$' \
        | grep -vE '^v2\.0\.' \
        | sort -V \
        | tail -n1
}

# The only tracked change the clone may have is the local-only [workspace] line in Cargo.toml.
# It keeps cargo from treating scratch/ytm-rs as part of another project's workspace. It is never
# committed and the exported patches do not contain it.
require_clean_clone() {
    local branch extra
    branch=$(git -C "$src" rev-parse --abbrev-ref HEAD)
    [[ $branch == normandy ]] || die "$src is on '$branch', not on 'normandy' (git -C $src checkout normandy)"

    if ! git -C "$src" diff --quiet -- . ':(exclude)Cargo.toml'; then
        die "$src has changes to files other than Cargo.toml. Commit or undo them first: git -C $src status"
    fi
    if ! git -C "$src" diff --cached --quiet; then
        die "$src has staged changes. Unstage or commit them first: git -C $src status"
    fi
    if [[ -n $(git -C "$src" ls-files --others --exclude-standard) ]]; then
        die "$src has untracked files. Move or remove them first: git -C $src status"
    fi
    if ! git -C "$src" diff --quiet -- Cargo.toml; then
        # Added lines may only be the blank line and [workspace]; nothing may be removed.
        extra=$(git -C "$src" diff --unified=0 -- Cargo.toml | grep -E '^[+-][^+-]' | grep -vE '^\+\[workspace\]$' || true)
        [[ -z $extra ]] || die "$src has changes to Cargo.toml other than the local [workspace] line:
$extra"
    fi
}

workspace_line_present() {
    grep -qx '\[workspace\]' "$src/Cargo.toml"
}

ensure_workspace_line() {
    workspace_line_present || printf '\n[workspace]\n' >> "$src/Cargo.toml"
}

# Set pkgver and put pkgrel back to 1; epoch stays as it is.
set_version() {
    sed -i -e "s/^pkgver=.*/pkgver=$1/" -e 's/^pkgrel=.*/pkgrel=1/' "$pkg_dir/PKGBUILD"
}

# Replace the sha512sums=('...' ...) block, keeping everything else in the PKGBUILD as it is.
replace_checksums() {
    local file=$1
    shift
    local sums=("$@")
    local tmp="$file.tmp.$$" skip=0 line i
    while IFS= read -r line; do
        if [[ $line == sha512sums=\(* ]]; then
            skip=1
            printf "sha512sums=("
            for i in "${!sums[@]}"; do
                if (( i == 0 )); then
                    printf "'%s'" "${sums[i]}"
                else
                    printf "\n    '%s'" "${sums[i]}"
                fi
            done
            printf ")\n"
            continue
        fi
        if (( skip )); then
            if [[ $line == *")" ]]; then
                skip=0
            fi
            continue
        fi
        printf '%s\n' "$line"
    done < "$file" > "$tmp"
    mv "$tmp" "$file"
}

# Replace the source=(...) block with the upstream tarball and the patches given, in order (makepkg only
# copies what source names, and prepare() applies what it finds: a new patch must be listed), keeping
# everything else in the PKGBUILD as it is.
replace_sources() {
    local file=$1
    shift
    local patches=("$@")
    local tmp="$file.tmp.$$" skip=0 line patch
    while IFS= read -r line; do
        if [[ $line == source=\(* ]]; then
            skip=1
            # $pkgver stays literal: makepkg fills it in.
            printf '%s' "source=(\"ytm-rs-\$pkgver.tar.gz::$pkg_url/archive/refs/tags/v\$pkgver.tar.gz\""
            for patch in "${patches[@]}"; do
                printf '\n    "%s"' "$patch"
            done
            printf ")\n"
            # A one-line source=(...) ends on its own line.
            if [[ $line == *")" ]]; then
                skip=0
            fi
            continue
        fi
        if (( skip )); then
            if [[ $line == *")" ]]; then
                skip=0
            fi
            continue
        fi
        printf '%s\n' "$line"
    done < "$file" > "$tmp"
    mv "$tmp" "$file"
}

download_tarball() {
    local version=$1 tarball=$work/src/ytm-rs-$version.tar.gz
    mkdir -p "$work/src"
    if [[ ! -f $tarball ]]; then
        echo "Downloading $pkg_url/archive/refs/tags/v$version.tar.gz"
        curl -L --fail --silent --show-error --output "$tarball" "$pkg_url/archive/refs/tags/v$version.tar.gz"
    fi
}

refresh_checksums() {
    local version=$1 tarball=$work/src/ytm-rs-$version.tar.gz sums=() names=() patch
    download_tarball "$version"
    sums+=("$(sha512sum "$tarball" | cut -d' ' -f1)")
    for patch in "$pkg_dir"/0*.patch; do
        sums+=("$(sha512sum "$patch" | cut -d' ' -f1)")
        names+=("${patch##*/}")
    done
    replace_sources "$pkg_dir/PKGBUILD" "${names[@]}"
    replace_checksums "$pkg_dir/PKGBUILD" "${sums[@]}"
}

# The tag the normandy branch is based on: the nearest stable upstream tag in its history.
base_tag() {
    git -C "$src" describe --tags --abbrev=0 --match 'v[0-9]*' --exclude '*nightly*' --exclude 'v2.0.*' normandy
}

# Re-export the numbered patches from <base tag>..normandy and update pkgver, pkgrel and the sums.
export_patches() {
    local tag version
    tag=$(base_tag)
    version=${tag#v}
    if [[ ! $tag =~ ^v[0-9]+\.[0-9]+\.[0-9]+$ ]]; then
        die "the branch is based on '$tag', not a stable vX.Y.Z tag"
    fi
    local old_version old_release old_sums
    old_version=$(packaged_version)
    old_release=$(packaged_release)
    old_sums=$(sums_block)
    echo "Exporting $tag..normandy to $pkg_dir/"
    rm -f "$pkg_dir"/0*.patch
    git -C "$src" format-patch -N --zero-commit --no-signature "$tag..normandy" -o "$root/$pkg_dir"
    set_version "$version"
    refresh_checksums "$version"
    # The same upstream version with other patches is a new build of it: a higher pkgrel, so pacman sees
    # an upgrade (a new upstream version starts again at 1, and an export that changed nothing leaves it).
    if [[ $version == "$old_version" ]]; then
        if [[ $(sums_block) == "$old_sums" ]]; then
            sed -i "s/^pkgrel=.*/pkgrel=$old_release/" "$pkg_dir/PKGBUILD"
        else
            sed -i "s/^pkgrel=.*/pkgrel=$((old_release + 1))/" "$pkg_dir/PKGBUILD"
        fi
    fi
    echo "Patches and checksums updated for $version-$(packaged_release)."
}

print_next_steps() {
    local files=$1 steps=$2
    cat <<EOF

The rebase stopped on $steps.
Conflicting files:
$files

Nothing was forced. Resolve the conflicts in those files, then run:

  git -C $src add <the files above>
  git -C $src rebase --continue
  bash scripts/ytm-rs-update.sh export
  cargo test --manifest-path $src/Cargo.toml
  bash scripts/ytm-rs-update.sh build

Run export before cargo: the rebase set the local [workspace] line aside and export puts it
back; without it cargo takes $src for part of the normandy-shell workspace and refuses to build.
A rebase without conflicts can still fail to compile (upstream may rename what a patch uses),
so test before building; fixes go in a new commit on normandy, then export again.

To give up instead:

  git -C $src rebase --abort
EOF
}

do_rebase() {
    local target=$1 current=$2 series head rest n number subject files
    series=$(git -C "$src" log --reverse --format='%H %s' "v$current..normandy")

    # The [workspace] line would make git refuse the rebase; set it aside and put it back after.
    local had_workspace=0
    if workspace_line_present; then
        had_workspace=1
        git -C "$src" checkout -- Cargo.toml
    fi

    echo "Rebasing $current..normandy onto $target"
    if ! git -C "$src" rebase --onto "$target" "v$current" normandy; then
        head=$(git -C "$src" rev-parse --verify --quiet REBASE_HEAD || true)
        number=0
        subject="unknown"
        n=0
        while IFS= read -r rest; do
            [[ -n $rest ]] || continue
            n=$((n + 1))
            if [[ ${rest%% *} == "$head" ]]; then
                number=$n
                subject=${rest#* }
                break
            fi
        done <<< "$series"
        files=$(git -C "$src" diff --name-only --diff-filter=U)
        print_next_steps "${files:-(none listed)}" "$(printf '%04d: %s' "$number" "$subject")"
        return 1
    fi

    if (( had_workspace )); then
        ensure_workspace_line
    fi
}

build_package() {
    local pkg_dir_abs=$root/$pkg_dir package
    echo "Building with makepkg (this takes a while)"
    # --cleanbuild: a new build of the same version unpacks over the last one's tree, where the
    # patches already made their new files, so applying them again would fail.
    BUILDDIR=$work/build PKGDEST=$work/pkg SRCDEST=$work/src LOGDEST=$work/log \
        makepkg -D "$pkg_dir_abs" --force --nodeps --cleanbuild
    package=$(ls -t "$work/pkg"/*.pkg.tar.zst 2>/dev/null | head -n1 || true)
    [[ -n $package ]] || die "makepkg finished but there is no package in $work/pkg"
    cat <<EOF

Built: $package

Quit ytm-rs first, then install the package with:

  sudo pacman -U $package
EOF
}

do_check() {
    local have newest
    git -C "$src" fetch --quiet origin --tags
    have=$(packaged_version)
    newest=$(newest_tag)
    [[ -n $newest ]] || die "no stable upstream tag found in $src"
    echo "Packaged version: $have"
    echo "Newest stable upstream tag: $newest"
    if [[ ${newest#v} == "$have" ]]; then
        echo "Up to date."
        exit 0
    fi
    echo "Update available: $have -> ${newest#v} (bash scripts/ytm-rs-update.sh update)"
    exit 10
}

do_update() {
    local tag=${1:-} current
    git -C "$src" fetch --quiet origin --tags
    [[ -n $tag ]] || tag=$(newest_tag)
    [[ $tag == v* ]] || tag="v$tag"
    [[ -n $(git -C "$src" tag --list "$tag") ]] || die "there is no tag $tag in $src"

    current=$(packaged_version)
    git -C "$src" rev-parse --verify --quiet "refs/tags/v$current" >/dev/null \
        || die "pkgver $current in $pkg_dir/PKGBUILD is not an upstream tag"

    if [[ ${tag#v} == "$current" ]]; then
        echo "Up to date: the package is at $current and $tag is the same release."
        return 0
    fi

    require_clean_clone

    if (( DRY )); then
        cat <<EOF
Would run, and change nothing (--dry-run):
  1. git -C $src rebase --onto $tag v$current normandy
  2. bash scripts/ytm-rs-update.sh export
       (format-patch $tag..normandy into $pkg_dir/, set pkgver=${tag#v}, pkgrel=1,
        download v${tag#v} into $work/src and refresh sha512sums)
EOF
        if (( NOBUILD )); then
            echo "  3. skipped: --no-build was given"
        else
            echo "  3. makepkg -D $pkg_dir (package in $work/pkg)"
            echo "  4. print: sudo pacman -U $work/pkg/ytm-rs-normandy-1:${tag#v}-1-x86_64.pkg.tar.zst"
        fi
        return 0
    fi

    do_rebase "$tag" "$current" || return 1
    echo "Rebased onto $tag."
    export_patches
    if (( NOBUILD )); then
        echo "Skipped the build (--no-build)."
        return 0
    fi
    build_package
}

do_export() {
    require_clean_clone
    export_patches
    ensure_workspace_line
}

args=()
for arg in "$@"; do
    case $arg in
        --dry-run) DRY=1 ;;
        --no-build) NOBUILD=1 ;;
        -h|--help) usage; exit 0 ;;
        --*) usage >&2; exit 2 ;;
        *) args+=("$arg") ;;
    esac
done

command_name=${args[0]:-check}
tag_arg=${args[1]:-}
if (( ${#args[@]} > 2 )); then
    usage >&2
    exit 2
fi

case $command_name in
    check) do_check ;;
    update) do_update "$tag_arg" ;;
    export) do_export ;;
    build) build_package ;;
    *) usage >&2; exit 2 ;;
esac
