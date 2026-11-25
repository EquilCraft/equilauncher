# Russian strings: account switcher.
# The ids are the same as in the English file.

accounts-title = Аккаунты
accounts-count = { $n } из { $max }
accounts-playing = { $count ->
    [one] Играет на сервере { $servers }
   *[other] Играет на серверах { $servers }
}
accounts-needs-login = Нужно войти снова
accounts-add = Добавить аккаунт
accounts-limit = { $max ->
    [1] Не больше одного аккаунта
    [2] Не больше двух аккаунтов
    [3] Не больше трёх аккаунтов
    [4] Не больше четырёх аккаунтов
    [5] Не больше пяти аккаунтов
    [one] Не больше { $max } аккаунта
   *[other] Не больше { $max } аккаунтов
}
accounts-remove-confirm = Удалить аккаунт { $name }? Его сессия на сервере завершится.
accounts-cancel = Отмена
accounts-remove = Удалить
