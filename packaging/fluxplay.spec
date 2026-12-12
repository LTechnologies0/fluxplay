# Fichier spec RPM pour FluxPlay (Fedora / RHEL / OpenSUSE).
# Construction : rpmbuild -ba packaging/fluxplay.spec (avec le binaire release dans SOURCES)
#   ou via fpm : fpm -s dir -t rpm -n fluxplay -v 0.4.0 ...
Name:           fluxplay
Version:        0.4.0
Release:        1%{?dist}
Summary:        FluxPlay — Lecteur IPTV multimédia cross-platform (mpv / FFmpeg)

License:        MIT
URL:            https://github.com/LTechnologies0/fluxplay
Source0:        fluxplay-%{version}.tar.gz
BuildArch:      x86_64 aarch64

BuildRequires:  gcc gcc-c++ make pkgconfig
BuildRequires:  libmpv-devel ffmpeg-devel
Requires:       libmpv >= 0.38
Requires:       ffmpeg-libs
Requires:       gtk3 libXkbcommon wayland-libs-client libGL libasound

%description
FluxPlay est un lecteur IPTV moderne et cross-platform conçu pour la lecture de
flux et de playlists médiatiques (HLS, DASH, UDP/RTP, fichier local). Il
s'appuie sur libmpv + FFmpeg pour le décodage et propose une interface
Material Expressive (Iced).

Fonctionnalités principales :
- Lecture de playlists M3U / Xtream Codes / fichier local
- Décodage matériel via FFmpeg (H.264, H.265, VP9, AV1)
- Guide des programmes (EPG) avec cache borné
- Contrôle du débit d'images (plafond FPS) et identité (source_id, id)
- Interface réactive Material Expressive (Iced)

Le paquet embarque libmpv et les librairies FFmpeg dans /opt/fluxplay/lib
pour fonctionner sur des hôtes sans ffmpeg-libs système.

%prep
# Le binaire release préconstruit est fourni dans SOURCES par le workflow CI.
%setup -q -n fluxplay-%{version} || true

%build
# Rien à compiler : le binaire release est déjà construit par Cargo (CI).

%install
rm -rf $RPM_BUILD_ROOT
mkdir -p %{buildroot}%{_bindir}
mkdir -p %{buildroot}%{_libdir}/fluxplay
mkdir -p %{buildroot}%{_datadir}/applications
mkdir -p %{buildroot}%{_datadir}/icons/hicolor/256x256/apps
mkdir -p %{buildroot}%{_metainfodir}

# Binaire principal
install -m 0755 fluxplay %{buildroot}%{_bindir}/fluxplay

# Librairies bundlées (libmpv + FFmpeg) si présentes
cp -a lib %{buildroot}%{_libdir}/fluxplay/ 2>/dev/null || true

# Entrée bureau
install -m 0644 packaging/fluxplay.desktop %{buildroot}%{_datadir}/applications/fluxplay.desktop

# Icône
install -m 0644 ../../crates/fluxplay/assets/fluxplay-256.png \
  %{buildroot}%{_datadir}/icons/hicolor/256x256/apps/fluxplay.png 2>/dev/null || true

# AppData / metainfo
install -m 0644 packaging/fluxplay.xml %{buildroot}%{_metainfodir}/app.fluxplay.FluxPlay.metainfo.xml 2>/dev/null || true

%post
/bin/touch --no-create %{_datadir}/icons/hicolor 2>/dev/null || :
/usr/bin/gtk-update-icon-cache %{_datadir}/icons/hicolor 2>/dev/null || :
/usr/bin/update-desktop-database %{_datadir}/applications 2>/dev/null || :

%postun
if [ $1 -eq 0 ] ; then
  /bin/touch --no-create %{_datadir}/icons/hicolor 2>/dev/null || :
  /usr/bin/gtk-update-icon-cache %{_datadir}/icons/hicolor 2>/dev/null || :
  /usr/bin/update-desktop-database %{_datadir}/applications 2>/dev/null || :
fi

%files
%{_bindir}/fluxplay
%{_libdir}/fluxplay/lib/*
%{_datadir}/applications/fluxplay.desktop
%{_datadir}/icons/hicolor/256x256/apps/fluxplay.png
%{_metainfodir}/app.fluxplay.FluxPlay.metainfo.xml

%changelog
* Sat Dec 12 2026 FluxPlay <packaging@fluxplay.app> 0.4.0-1
- Première publication multi-paquets RPM
