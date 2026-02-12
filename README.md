
## Настройка рзрешений для работы пользователем

    $ sudo nano /etc/udev/rules.d/99-stc8h.rules

вводим 

    SUBSYSTEM=="hidraw", ATTRS{idVendor}=="34bf", ATTRS{idProduct}=="1001", MODE="0666"

и перезачитываем правила `udev` подсистемы такими командами:

    $ sudo udevadm control --reload-rules
    $ sudo udevadm trigger