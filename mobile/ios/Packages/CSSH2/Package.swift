// swift-tools-version: 5.9
import PackageDescription

let package = Package(
    name: "CSSH2",
    platforms: [.iOS(.v16), .macOS(.v13)],
    products: [.library(name: "CSSH2", targets: ["CSSH2"])],
    dependencies: [
        .package(url: "https://github.com/krzyzanowskim/OpenSSL-Package.git", exact: "3.6.5000")
    ],
    targets: [
        .target(
            name: "CSSH2",
            dependencies: [.product(name: "OpenSSL", package: "OpenSSL-Package")],
            path: "Vendor/libssh2",
            exclude: ["COPYING", "src/CMakeLists.txt", "src/Makefile.am", "src/Makefile.inc",
                      "src/libssh2.rc", "src/libssh2_config_cmake.h.in"],
            sources: ["src"],
            publicHeadersPath: "include",
            cSettings: [
                .define("HAVE_LIBSSL"), .define("LIBSSH2_OPENSSL"),
                .define("HAVE_LIBZ"), .define("LIBSSH2_HAVE_ZLIB"),
                .define("STDC_HEADERS"), .define("HAVE_STDLIB_H"), .define("HAVE_STDIO_H"),
                .define("HAVE_INTTYPES_H"), .define("HAVE_UNISTD_H"), .define("HAVE_ALLOCA"),
                .define("HAVE_ALLOCA_H"), .define("HAVE_ARPA_INET_H"), .define("HAVE_NETINET_IN_H"),
                .define("HAVE_SYS_SOCKET_H"), .define("HAVE_SYS_UN_H"), .define("HAVE_SYS_IOCTL_H"),
                .define("HAVE_SYS_PARAM_H"), .define("HAVE_SYS_SELECT_H"), .define("HAVE_SYS_TIME_H"),
                .define("HAVE_SYS_UIO_H"), .define("HAVE_GETTIMEOFDAY"), .define("HAVE_SELECT"),
                .define("HAVE_SNPRINTF"), .define("HAVE_STRTOLL"),
                .define("HAVE_O_NONBLOCK"), .define("HAVE_FIONBIO")
            ],
            linkerSettings: [.linkedLibrary("z")]
        )
    ],
    cLanguageStandard: .c11
)
