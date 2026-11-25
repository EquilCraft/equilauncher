# Russian strings: Play, progress, errors and the game state.
# The ids are the same as in the English file.

play-ready = Играть
play-in-game = В игре
play-cancel = Отмена
play-close = Закрыть
play-ok = Понятно
play-retry = Повторить
play-settings = Настройки

# The status on the left of the action zone.
play-checking-updates = Проверяем обновления
play-others =
    { $count ->
        [one] Играет { $names }
       *[other] Играют { $names }
    }
play-and = и
play-already = { $name } уже играет на этом сервере
play-downloading = Загрузка файлов
play-downloaded = { $done } из { $total }
play-waiting-lock = Сервер готовится для другой игры

# Inside the Play button.
play-preparing = Подготовка
play-checking = Проверка файлов
play-waiting = Ожидание
play-starting = Запуск
play-percent = { $n } %

# E9, above the action zone.
play-exit-error = Игра закрылась с ошибкой. Причину покажет режим отладки.

# G4.
play-no-java-title = Сервер не запускается на вашей системе
play-no-java-body = У этого сервера нет Java для { $os } на { $arch }.
# G5.
play-tamper-title = Игра остановлена
play-tamper-body = Во время игры изменились файлы сервера. Нажмите «Играть», чтобы запустить снова.
# G6.
play-untrusted-title = Файлы сервера не прошли проверку
play-untrusted-body = Запуск отменён. Если ошибка повторится, сообщите администрации.
# G7.
play-download-title = Не удалось скачать файлы
play-download-body = Проверьте подключение и попробуйте снова. Скачанное сохранится.
# G8.
play-java-busy-title = Java занята другой игрой
play-java-busy-body = Закройте другую игру из этого лаунчера и нажмите «Играть» снова.
# The account no longer sees the server.
play-unavailable-title = Сервер недоступен
play-unavailable-body = У вашего аккаунта больше нет доступа к этому серверу. Список серверов обновлён.
# Any other failure; a backend's refusal puts its own message in the body.
play-failed-title = Не удалось запустить игру
play-failed-body = Попробуйте ещё раз. Если ошибка повторится, сообщите администрации.

# G11.
play-notice-links = Папка config у этого аккаунта своя: её изменения не перейдут на другие аккаунты.

# Names of systems and architectures in G4.
play-os-windows = Windows
play-os-linux = Linux
play-os-macos = macOS
play-os-bsd = BSD
play-arch-x86_64 = x86-64
play-arch-arm64 = ARM
