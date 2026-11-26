# Russian strings: tray menu.
# The ids are the same as in the English file.

# Меню (I1–I3).
tray-games = Запущенные игры
tray-open = Открыть лаунчер
tray-accounts = Аккаунты
tray-quit = Выйти
tray-quit-ask = Выйти…
tray-playing = играет
tray-needs-login = нужен вход

# G9: выход при запущенных играх.
tray-quit-title = Игры ещё запущены
tray-quit-body =
    { $count ->
        [one] Если выйти из лаунчера, { $names } тоже закроется.
       *[other] Если выйти из лаунчера, { $names } тоже закроются.
    }
tray-quit-all = все запущенные игры
tray-quoted = «{ $name }»
tray-quit-cancel = Отмена
tray-quit-confirm = Выйти и закрыть игры
