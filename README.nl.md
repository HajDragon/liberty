<p align="center"><img src="ui/public/icon.svg" alt="" width="88"></p>

<h1 align="center">Liberty</h1>

<p align="center"><a href="README.md">English</a> · Nederlands · <a href="README.fa.md">فارسی</a> · <a href="README.zh-CN.md">简体中文</a> · <a href="README.ru.md">Русский</a></p>

<p align="center">Een lokale webontwikkelomgeving voor Windows: Nginx, PHP en MySQL met <code>.test</code>-sites,<br>HTTPS, een database-editor en Laravel-tools, allemaal in één draagbare map.</p>

<p align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="docs/images/dashboard-dark.png">
    <img src="docs/images/dashboard-light.png" alt="Het dashboard van Liberty: Nginx, PHP en MySQL draaien, met twee .test-sites" width="900">
  </picture>
</p>

> **Vroege versie (0.2.0).** Geschikt voor dagelijks ontwikkelen met Laravel en PHP, maar lees
> eerst de [bekende beperkingen](#known-limits) voordat je erop vertrouwt voor gegevens die je
> niet kwijt mag raken. De app zelf is in het Engels; daarom staan knoppen hieronder in het Engels.

## Wat je krijgt

- **Sites.** Elke map in `www` wordt `naam.test`, met een eigen certificaat. Mappen op een andere
  plek kun je toevoegen. Een nieuw PHP-, statisch, Laravel-, Symfony- of WordPress-project maak je
  met één formulier.
- **PHP.** Versies 8.0 tot en met 8.6 naast elkaar, per site te kiezen, met schakelaars voor
  extensies en instellingen.
- **Databases.** Standaard MySQL, of MariaDB of PostgreSQL als je dat liever hebt. Rijen bekijken
  en bewerken, SQL schrijven, een relatiediagram bekijken, CSV importeren en exporteren, back-ups
  maken en terugzetten. Ook het SQLite-bestand van een Laravel-project kun je openen.
- **Laravel.** Statuscontroles met herstelknoppen, `.env`-wijzigingen die je ziet voordat ze worden
  opgeslagen, Vite, queue, scheduler en Reverb, logs, onderschepte mail, migraties met snapshots,
  Artisan en mislukte jobs.
- **Laravel Rust en Laravel Go (bèta).** Hetzelfde scherm maakt, draait en beheert ze, met een
  pakketbrowser voor Cargo en Go-modules (en voor Composer). Beide zijn bèta's en kunnen nog geen
  mail via SMTP versturen, dus Mailpit vangt die niet op. Rust vereist rustup en de Microsoft C++
  build tools.
- **Extra's.** Redis, Meilisearch, S3-compatibele opslag (RustFS) en Mailpit.
- **Codeeragents.** Een kleine MCP-server laat een agent de status, logs en mail bekijken en servers
  starten, zonder rechten om te verwijderen of terug te zetten.

Downloads worden vóór installatie gecontroleerd met een vastgelegde SHA-256, en de servers
luisteren alleen op `127.0.0.1`.

## Installeren

**Je hebt nodig:** 64-bits Windows 10 of 11, de
[Microsoft Visual C++ Redistributable](https://learn.microsoft.com/en-us/cpp/windows/latest-supported-vc-redist)
en WebView2 (onderdeel van Windows 11).

1. Download het zipbestand bij [Releases](../../releases).
2. Pak het uit in een lege map waarin je mag schrijven, bijvoorbeeld `C:\Liberty`. Alles wat
   Liberty installeert en aanmaakt, blijft in die map.
3. Start `liberty.exe`. De programma's zijn nog niet digitaal ondertekend, dus Windows kan
   "Windows heeft uw pc beschermd" tonen: kies **Meer informatie** en dan **Toch uitvoeren**.
4. Kies op het Dashboard **Install** (een paar honderd MB) en daarna **Start all**.

Als je het venster sluit, blijft Liberty in het systeemvak actief. **Quit** daar stopt alles.

## Je eerste Laravel-site

1. Maak bij **Sites** een project van het type Laravel met de naam `shop`, of voeg de map van een
   bestaand project toe.
2. Kies **Update hosts file** op het Dashboard, zodat `shop.test` in je browser opent.
3. Kies bij **Sites** **Trust it**, zodat HTTPS geen waarschuwing geeft. Windows vraagt eerst om
   toestemming.
4. Druk bij **Laravel** op **Set up project**, of los de statuspunten één voor één op.
5. Start onder **Processes** Vite en de queue, en kies dan **Open site**.

![Laravel-processen en -services van een project](docs/images/laravel.png)

## Databases

Het scherm **Database** toont je servers en de database van elk Laravel-project.

![Rijen bewerken in de database van een project](docs/images/database.png)

## PHP

![PHP-versies en schakelaars voor extensies](docs/images/php.png)

## Uiterlijk

Wit (standaard), zwart en drie kleurrijke glasthema's, elk met een optionele achtergrondfoto: een
van de tien meegeleverde, of je eigen foto.

![Instellingen voor thema en achtergrondfoto](docs/images/appearance.png)

Meer over hoe elk onderdeel werkt: **[de handleiding](docs/guide.md)** (in het Engels).

## Wat Liberty op je pc verandert

Alles staat in de map van Liberty, behalve het volgende. De eerste drie gebeuren alleen als jij
daarom vraagt.

| Wijziging | Wanneer | Ongedaan maken |
|---|---|---|
| Regels tussen `# liberty begin` en `# liberty end` in het hosts-bestand van Windows (een kopie wordt bewaard als `hosts.liberty.bak`) | **Update hosts file**; Windows vraagt om beheerdersrechten | Verwijder die regels als beheerder |
| Een certificeringsinstantie bij de vertrouwde basiscertificaten van je Windows-account | **Trust it** bij Sites | **Remove trust** bij Sites |
| PHP toegevoegd aan je gebruikers-PATH | **Use default PHP in terminals** bij PHP | Zet de schakelaar uit |
| Venstergegevens zoals de SQL-geschiedenis in `%LOCALAPPDATA%\dev.liberty.app` | Liberty gebruiken | Verwijder de map |

In je projecten schrijft Liberty alleen wat jij toepast: `.env`-wijzigingen, wat een herstelknop of
Artisan-opdracht doet, en `.mcp.json` als je codeeragents koppelt.

**Databaseaccounts hebben standaard geen wachtwoord.** De servers accepteren alleen verbindingen
vanaf deze pc, maar elk programma erop kan de gegevens lezen. Stel er een in onder **Servers**.

**Liberty verwijderen:** gebruik de kolom "Ongedaan maken" hierboven, kies **Quit** in het
systeemvak en verwijder de map. **In die map staan je databases en de projecten in `www`; kopieer
eerst wat je wilt bewaren.**

## Problemen oplossen

| Probleem | Wat je doet |
|---|---|
| De browser kan `naam.test` niet vinden | **Update hosts file** op het Dashboard |
| Certificaatwaarschuwing | **Trust it** bij Sites |
| Firefox of Zen waarschuwt nog steeds | Die hebben een eigen lijst: importeer `certs\liberty-ca.crt` uit de map van Liberty in hun certificaatinstellingen, in plaats van de waarschuwing te accepteren |
| "port 80 is already used by …" | Een ander programma (IIS, XAMPP, Laragon, Herd, een andere MySQL) gebruikt de poort. Stop het, of wijzig de poort onder **Servers** |
| 502 Bad Gateway | PHP staat uit: **Start all**. Details staan onder **Logs** |
| Een terminal gebruikt een andere PHP | Een PHP in het systeem-PATH van Windows gaat vóór die van Liberty. Haal hem daar weg en open een nieuwe terminal |
| Lege pagina terwijl Vite draait, bij strenge beveiligingsheaders | Voeg `host: 'localhost'` toe onder `server` in `vite.config.js` en sta dit toe in je headers |

<a name="known-limits"></a>

## Bekende beperkingen

- Alleen Windows. Geen installatieprogramma en geen automatische updates.
- Nog niet getest: PHP aan PATH toevoegen en het menu in het systeemvak.
- Xdebug en de Redis-extensie zijn de enige extensies die Liberty kan downloaden, en voor PHP 8.6 is er nog geen download.

## Zelf bouwen

Vereist Rust, Node.js en pnpm. Zie de [ontwikkelnotities](docs/development.md) (in het Engels).

```powershell
pnpm --dir ui install
cargo build --release -p hosts-helper -p liberty-cli
ui\node_modules\.bin\tauri.cmd build
```

De drie programma's komen in `target\release`.

## Licentie

[GPL-3.0-or-later](LICENSE). Het lettertype, de foto's en de pictogrammen houden hun eigen
voorwaarden; zie [NOTICE.md](NOTICE.md). De fotocredits staan in
[ui/public/wallpapers](ui/public/wallpapers/README.md).

Liberty is niet verbonden aan Laravel of aan de projecten waarvan het de servers downloadt.
