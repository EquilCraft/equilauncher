# English strings: Play, progress, errors and the game state.
# Ids are `play-<name>`; the Russian file has the same ids.

play-ready = Play
play-in-game = In game
play-cancel = Cancel
play-close = Close
play-ok = OK
play-retry = Retry
play-settings = Settings

# The status on the left of the action zone.
play-checking-updates = Checking for updates
play-others =
    { $count ->
        [one] { $names } is playing
       *[other] { $names } are playing
    }
play-and = and
play-already = { $name } already plays on this server
play-downloading = Downloading files
play-downloaded = { $done } of { $total }
play-waiting-lock = The server is being prepared for another game

# Inside the Play button.
play-preparing = Preparing
play-checking = Checking files
play-waiting = Waiting
play-starting = Starting
play-percent = { $n } %

# E9, above the action zone.
play-exit-error = The game closed with an error. Debug mode shows why.

# G4.
play-no-java-title = This server does not run on your system
play-no-java-body = This server has no Java for { $os } on { $arch }.
# G5.
play-tamper-title = The game was stopped
play-tamper-body = The server's files changed during play. Press Play to start again.
# G6.
play-untrusted-title = Server files failed verification
play-untrusted-body = The launch was cancelled. If this happens again, tell the administration.
# G7.
play-download-title = Could not download the files
play-download-body = Check your connection and try again. What was downloaded is kept.
# G8.
play-java-busy-title = Java is in use by another game
play-java-busy-body = Close the other game from this launcher, then press Play again.
# The account no longer sees the server.
play-unavailable-title = This server is not available
play-unavailable-body = Your account no longer has access to this server. The list of servers is updated.
# Any other failure; a backend's refusal puts its own message in the body.
play-failed-title = Could not start the game
play-failed-body = Try again. If this happens again, tell the administration.

# G11.
play-notice-links = This account has its own config folder: changes in it do not reach the other accounts.

# Names of systems and architectures in G4.
play-os-windows = Windows
play-os-linux = Linux
play-os-macos = macOS
play-os-bsd = BSD
play-arch-x86_64 = x86-64
play-arch-arm64 = ARM
