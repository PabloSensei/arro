# Откуда `src/idea-words.txt`

| Что | Откуда | Лицензия |
|---|---|---|
| `jetbrains.dic` | [intellij-community](https://github.com/JetBrains/intellij-community), модуль spellchecker; в установленной IDEA — `lib/intellij.spellchecker.jar`, `com/intellij/spellchecker/jetbrains.dic` | Apache-2.0 |
| `javafx.dic` | intellij-community, плагин JavaFX; в установленной IDEA — `plugins/javaFX/lib/modules/intellij.javaFX.jar`, `dictionaries/javafx.dic` | Apache-2.0 |

Файлы сняты только на чтение из установленной IntelliJ IDEA (сборка 262.10315.125) 2026-11-29.

Словари плагинов, которых нет в открытой сборке IntelliJ (Spring, Jakarta EE, Docker, Kubernetes, CSS, JavaScript, Vue и других), не используются. Слова фреймворков, которые нужны коду Java, записаны в `src/builtin.txt` для Arro отдельно.

Не взяты словари естественных языков и `names.dic`: имена людей остаются опечатками, как и настоящие опечатки.

Что изменено при переносе, как требует раздел 4(b) Apache-2.0: два словаря слиты в один файл, повторы удалены, в начало добавлен заголовок с копирайтом и источниками. Сами слова оставлены в написании исходников.
