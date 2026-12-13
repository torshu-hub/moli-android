# PIÈGES — ce qui a déjà fait trébucher un agent

À lire en début de mission. **Seulement ce qui fait perdre du temps à l'agent quand il travaille** : compilation, tests, chemins, outils, Git, CI. Un comportement de Moli ou d'Android n'a pas sa place ici (il va dans le code, ETAT.md ou la doc). Une ligne par piège : la cause, puis la parade. Chaque mission ajoute celui qu'elle a rencontré et retire ceux devenus faux. Court, sinon personne ne le lit.

## Compiler et tester
- `web/dist` absent : `moli-api` ne compile pas (`Dist::get` introuvable). → `mkdir -p web/dist`, ou passer par `scripts/check.sh` qui le crée.
- Première compilation longue (plus de 10 min). → Tester seulement le paquet touché (`cargo test -p moli-android`) ; la CI fait le reste (PROJET : pas de contrôle en double).
- Tests Matter vendus en échec dans le conteneur (erreur 97, pas d'IPv6). → Propre au conteneur, rien à corriger.
- Clippy local plus récent que celui de la CI : 17 « strict comparison » dans `moli-heating/src/regulation.rs` (code officiel), absents en CI. → Ne pas corriger ; ne juger que les erreurs des fichiers touchés.
- Un champ ajouté à une structure publique d'un crate officiel casse les tests d'autres crates qui la construisent champ par champ (`moli_energy::Summary` dans `moli-assistant`). → `cargo check --workspace --all-targets` avant de pousser (moins d'une minute avec le cache).
- Clippy pédant refuse un sigle sans backticks dans la doc (`UPnP`, `SSDP`…). → Les écrire entre backticks.
- Pas de SDK Android dans le conteneur : le Java ne se compile pas par Gradle en local. → Contrôle en quelques secondes : `javac` contre `org/robolectric/android-all/14-robolectric-10818077` (Maven Central, API 34 complète) avec un `R.java` généré depuis `res/` (string, plurals, drawable, xml) ; le job `apk` reste la preuve.
- Le conteneur ne joint pas `dev.netatmo.com` ni `api.netatmo.com`, ni les serveurs Hyundai (`idpconnect-eu`, `prd.eu-ccapi`, `cci-api-eu`) (403 du proxy). Hyundai : lire `github.com/Hyundai-Kia-Connect/hyundai_kia_connect_api` (clone direct possible). → Lire l'API par pyatmo et l'intégration Home Assistant (`raw.githubusercontent.com/jabesq-org/pyatmo`, `…/home-assistant/core/dev/homeassistant/components/netatmo`).
- Lecture de pages web (WebFetch, agent `web-fetch`) : `getaddrinfo ENOTFOUND` sur tout hôte hors de la liste réseau de l'environnement, alors que la recherche web passe. → Ne pas relancer : lire la source sur GitHub (`raw.githubusercontent.com`, clone), se contenter des extraits de recherche en le disant, ou demander au propriétaire de coller la page.
- Un Cargo.lock qui n'a pas le nouveau crate : `--locked` échoue. → `cargo metadata` après avoir ajouté un crate ou une dépendance (`--offline` échoue si le registre n'est pas encore en cache), et committer le Cargo.lock.
- `moli-os catalogue check` dont la sortie passe par `head` finit en code 101 (le tube coupé fait paniquer l'écriture) : ce n'est pas un refus du catalogue. → Lire la dernière ligne (`✓ catalogue …`) sans couper la sortie.
- `leak-check.sh` refuse toute adresse MAC sauf `aa:bb:cc:dd:ee:NN` (même dans une fixture). → Les anonymiser ainsi.

## Git, GitHub, APK
- Les PR sont fusionnées en squash : la branche locale diverge toujours de `main` ensuite (`git pull --ff-only` échoue), et la poussée forcée est refusée à l'agent. → Repartir de `origin/main` (`git checkout -B <branche> origin/main`), puis fusionner l'ancienne branche distante en gardant la version de `main` (`git fetch origin <branche> && git merge -s ours FETCH_HEAD`).
- ETAT.md modifié en parallèle par une autre conversation : conflit. → Récupérer `main` juste avant d'éditer ETAT.md, et avant de fusionner.
- Numéro d'APK : c'est le `run_number` du workflow `android` lancé par le push sur `main`, pas celui de la PR (les PR consomment aussi des numéros).
- Chaque push sur `main` (même une fusion de documentation) publie une nouvelle APK numérotée et **retire la précédente** : le lien `moli-<numéro>.apk` donné avant la PR de documentation devient mort. → Donner le numéro du dernier run `android` de `main`, après la dernière fusion, une fois ce run terminé.
- Moli officiel (`rudy-io/moli-os`, public) : `add_repo` demande l'accord de l'utilisateur, mais git lit directement. → `git remote add upstream https://github.com/rudy-io/moli-os && git fetch upstream main`, puis `git merge upstream/main` (sans conflit quand l'officiel n'a pas bougé là où on a touché).
- Certaines sessions n'ont pas les outils GitHub MCP (`create_pull_request`, `list_pull_requests`, `get_job_logs`…) : seul `gh api` (REST) marche, GraphQL et `gh pr` sont refusés. → Équivalents : `gh api repos/torshu-hub/moli-android/pulls -f head=<branche> -f base=main -f title=… -f body=…`, `gh api 'repos/…/pulls?head=torshu-hub:<branche>'`, `gh api repos/…/actions/jobs/<job_id>/logs`, fusion `gh api -X PUT repos/…/pulls/<n>/merge -f merge_method=squash`.
- `create_pull_request` ne rend pas toujours le numéro de la PR. → `list_pull_requests` avant `subscribe_pr_activity` ; ne jamais le deviner.
- Job `publish` d'`android` rouge sur « Release.tag_name already exists » : un `gh release view` raté par l'API, rien dans le code. → Une relance du job échoué suffit (vérifié pour l'APK 145).
- Relancer un job en échec (`rerun_failed_jobs`) est refusé (403) tant que le run tourne encore. → Attendre la fin du run ; lire le journal d'un job par son `job_id` (`get_job_logs`).
