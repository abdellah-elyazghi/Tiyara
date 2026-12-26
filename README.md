<p align="center"><img src="assets/logo.svg" width="96" alt=""></p>
<h1 align="center">Tiyara</h1>
<p align="center">Surveille et libère la mémoire de Windows 10 et 11.<br>
<b>Français</b> · <a href="README.en.md">English</a></p>

![Le tableau de bord de Tiyara](docs/tableau-de-bord.png)

Tiyara (« avion » en darija) est une application Windows native, écrite en Rust. Elle montre quels programmes
remplissent la mémoire et permet de les alléger, de les fermer ou de les empêcher de démarrer avec Windows.
L'interface est en français et en anglais.

## Fonctions

- **Mémoire :** RAM, commit et CPU en direct ; alléger les programmes, vider le cache, tout libérer en un clic.
- **Applis et bases :** démarrer et arrêter Oracle, SQL Server, PostgreSQL, VS Code, Discord et d'autres, avec des profils (code, bases, jeu, réunion).
- **Processus, services et démarrage :** trier, mettre en pause, fermer, désactiver, restaurer.
- **Historique sur 7 jours :** quand la RAM se remplit, et à cause de quel programme.
- **Nettoyage :** `node_modules`, fichiers temporaires de plus de 24 h, images Docker inutilisées.
- **Santé du PC :** batterie, températures et disques, si le PC donne ces mesures.
- **Automatisation :** allègement automatique et détection des fuites de mémoire.
- **Outils dev :** ports ouverts, plantages, limite mémoire de WSL2.
- **Sécurité :** signatures des programmes, score de risque, analyse avec Defender.
- **Près de l'horloge :** icône avec la RAM, le CPU ou le commit, et petit panneau au clic.

| Applis et bases | Historique |
|---|---|
| ![Applis et bases](docs/applis-et-bases.png) | ![Historique](docs/historique.png) |

<img src="docs/petit-panneau.png" width="260" alt="Le petit panneau près de l'horloge">

## Installer

1. Télécharge `Tiyara.exe` dans [Releases](../../releases).
2. Ouvre-le. L'exe n'est pas signé : si Windows affiche « Windows a protégé votre ordinateur », clique sur « Informations complémentaires », puis « Exécuter quand même ». `SHA256SUMS.txt` permet de vérifier le fichier.
3. Accepte la demande administrateur. Tiyara marche aussi sans, avec moins de fonctions.

Si tu choisis « Démarrer avec Windows », Tiyara se copie dans `C:\Program Files\Tiyara` et crée une tâche planifiée
pour se lancer sans redemander l'autorisation.

### Raccourcis

| Touches | Action |
|---|---|
| `Ctrl+Alt+R` | Alléger la RAM |
| `Ctrl+Alt+T` | Ouvrir Tiyara |
| `Ctrl+Alt+P` | Ouvrir le petit panneau |

### Désinstaller

Coupe « Démarrer avec Windows » dans les réglages et quitte Tiyara. Supprime ensuite `C:\Program Files\Tiyara` et `%APPDATA%\Tiyara`.
Avant cela, réactive les programmes que tu as désactivés au démarrage : leur sauvegarde est dans `%APPDATA%\Tiyara`.

## À savoir

- Le nettoyage supprime **définitivement**, sans passer par la corbeille, et seulement ce que tu coches et confirmes.
- Fermer un programme de force peut faire perdre un travail non enregistré.
- Tiyara n'envoie aucune donnée. Le bouton VirusTotal ouvre ton navigateur avec l'empreinte du fichier choisi.
- Le rapport et le journal exportés sur le Bureau décrivent ton PC : relis-les avant de les partager.

## Compiler

Il faut [Rust](https://rustup.rs) 1.90 ou plus récent et les outils C++ de Visual Studio.

    cargo build --release --locked

L'exe est dans `target\release\tiyara.exe`. Pour compiler, installer dans `%LOCALAPPDATA%\Programs\Tiyara` et créer un raccourci sur le Bureau :

    powershell -ExecutionPolicy Bypass -File .\build.ps1

Avant de proposer une modification :

    cargo fmt
    cargo clippy --locked --all-targets
    cargo test --locked

### Publier une version

Change `version` dans `Cargo.toml`, lance `cargo build`, complète `CHANGELOG.md`, puis pousse un tag du même numéro.
GitHub compile l'exe et le met dans Releases.

    git tag v3.1.0
    git push origin v3.1.0

## Code

| Fichier | Rôle |
|---|---|
| `src/worker.rs` | Tâches de fond, actions, profils, journal |
| `src/metrics.rs`, `src/memory.rs` | Compteurs ; alléger, vider le cache, éco, pause |
| `src/services.rs`, `src/apps.rs`, `src/startup.rs` | Services, applications, démarrage |
| `src/health.rs`, `src/leak.rs`, `src/automation.rs` | Diagnostic, fuites, allègement automatique |
| `src/ports.rs`, `src/crashes.rs`, `src/wsl.rs` | Ports, plantages, `.wslconfig` |
| `src/security.rs` | Signatures, score de risque, Defender |
| `src/install.rs` | Installation dans Program Files et démarrage avec Windows |
| `src/history.rs`, `src/cleaner.rs`, `src/pchealth.rs` | Historique, nettoyage, batterie, disques et températures |
| `src/catalog.rs` | Services, applications et processus protégés connus : à modifier pour en ajouter |
| `src/tray.rs`, `src/ui/` | Icône près de l'horloge, interface |

Chaque texte est écrit sur place avec `t("français", "english")`.

## Fichiers dans `%APPDATA%\Tiyara`

| Fichier | Contenu |
|---|---|
| `settings.json` | Langue, notifications, mini-fenêtre, applis ajoutées |
| `automation_config.json` | Allègement automatique et détecteur de fuites |
| `workspace_profiles.json` | Profils de travail |
| `saved_apps.json` | Emplacement des applications, pour les rouvrir |
| `history.csv` | Une mesure par minute, gardée 7 jours |
| `startup_backup.json`, `startup_files\` | Copie des entrées de démarrage désactivées |

## Licence

[MIT](LICENSE). Les icônes Phosphor et les polices gardent leur propre licence : voir [assets/licenses](assets/licenses).
