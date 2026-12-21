export const hostIcons = [
  { id: "ubuntu", name: "Ubuntu", src: "/host-icons/ubuntu.svg" },
  { id: "debian", name: "Debian", src: "/host-icons/debian.svg" },
  { id: "centos", name: "CentOS", src: "/host-icons/centos.svg" },
  { id: "centos-stream", name: "CentOS Stream", src: "/host-icons/centos.svg" },
  {
    id: "raspberry-pi",
    name: "Raspberry Pi OS",
    src: "/host-icons/raspberry-pi.svg",
  },
  { id: "opensuse", name: "openSUSE", src: "/host-icons/opensuse.svg" },
  { id: "suse", name: "SUSE", src: "/host-icons/suse.svg" },
  { id: "fedora", name: "Fedora", src: "/host-icons/fedora.svg" },
  {
    id: "rocky-linux",
    name: "Rocky Linux",
    src: "/host-icons/rocky-linux.svg",
  },
  { id: "almalinux", name: "AlmaLinux", src: "/host-icons/almalinux.svg" },
  { id: "arch-linux", name: "Arch Linux", src: "/host-icons/arch-linux.svg" },
  {
    id: "alpine-linux",
    name: "Alpine Linux",
    src: "/host-icons/alpine-linux.svg",
  },
  { id: "redhat", name: "Red Hat", src: "/host-icons/redhat.svg" },
  { id: "linux", name: "Linux", src: "/host-icons/linux.svg" },
  { id: "windows", name: "Windows", src: "/host-icons/windows.svg" },
  { id: "macos", name: "macOS", src: "/host-icons/macos.svg" },
  { id: "freebsd", name: "FreeBSD", src: "/host-icons/freebsd.svg" },
] as const;

export type HostIconId = (typeof hostIcons)[number]["id"];
