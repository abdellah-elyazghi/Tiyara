# Politique de sécurité / Security policy

## Français

### Versions prises en charge

Seule la dernière version publiée dans [Releases](https://github.com/elyazghiabdellah05-code/Tiyara/releases) reçoit des corrections.

### Signaler une faille

N'ouvrez pas d'issue publique. Utilisez l'onglet **Security** du dépôt, puis **Report a vulnerability** : le signalement reste privé.

Indiquez si possible la version de Tiyara, la version de Windows, les étapes pour reproduire le problème et son effet. Tiyara est maintenu par une seule personne, sur son temps libre : la réponse peut prendre quelques jours.

### Ce qui nous intéresse le plus

Tiyara peut tourner en administrateur. Les failles les plus graves sont donc celles qui permettraient à un programme sans droits :

- d'obtenir les droits administrateur grâce à Tiyara, par exemple en remplaçant l'exe installé dans `C:\Program Files\Tiyara` ou en détournant sa tâche planifiée ;
- de lui faire exécuter une commande, par exemple avec un nom de fichier ou un réglage piégé dans `%APPDATA%\Tiyara` ;
- de lui faire supprimer des fichiers hors de ce que l'utilisateur a coché.

### Vérifier le téléchargement

L'exe n'est pas signé. Comparez son empreinte avec `SHA256SUMS.txt`, publié dans la même version :

```powershell
Get-FileHash .\Tiyara.exe -Algorithm SHA256
```

## English

### Supported versions

Only the latest version in [Releases](https://github.com/elyazghiabdellah05-code/Tiyara/releases) gets fixes.

### Reporting a vulnerability

Please do not open a public issue. Use the repository's **Security** tab, then **Report a vulnerability**: the report stays private.

If you can, include the Tiyara version, the Windows version, the steps to reproduce the problem and its effect. Tiyara is maintained by one person in their free time, so an answer can take a few days.

### What matters most

Tiyara can run as administrator. The most serious flaws are those that would let an unprivileged program:

- gain administrator rights through Tiyara, for example by replacing the exe installed in `C:\Program Files\Tiyara` or hijacking its scheduled task;
- make it run a command, for example with a crafted file name or setting in `%APPDATA%\Tiyara`;
- make it delete files outside what the user ticked.

### Checking the download

The exe is not signed. Compare its hash with `SHA256SUMS.txt`, published with the same version, using the command above.
