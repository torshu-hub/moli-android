# ETAT — Moli OS Android

État actuel seulement, remplacé à chaque mise à jour. L'historique (PR, dates d'accord, essais, défauts corrigés) est dans `git log`.

## Jalon
Appli de tablette qui héberge Moli officiel (rattrapé jusqu'à `3d85541`) : moteur dans l'appli, redémarrage seul, réseau tenu, fuseau, APK signée. Tableau de bord officiel avec retouches tablette (menu complet visible, section ouverte en haut, Retour page par page). Intégrations : Open-Meteo, Meross, Netatmo, Hyundai, heures creuses.

## Branche, PR, APK
- Une branche et une PR par lot, fusionnée par l'agent (CI verte, rapport publié). Méthode : skill `livrer`.
- APK : la dernière publiée, `releases/download/apk/moli.apk` ; numéro = `run_number` du workflow `android` de `main`.

## Décisions actives
- DECISIONS.md ; identifiant `io.moli.android` ; écoute `0.0.0.0:8790` ; certificat propre (secret `ANDROID_SIGNING_BUNDLE`) ; code de la maison choisi au premier démarrage.
- Les intégrations se configurent dans l'**écran Android**, jamais par une page ajoutée au tableau de bord.
- Tout écart à DECISIONS ou à l'officiel est tranché par le propriétaire **avant** de coder.
- Garde : règle officielle gardée telle quelle (`[guard]` intouché).
- Automatisations : pas d'écran Android pour les créer ; le propriétaire les crée lui-même, guidé.

## Écarts avec Moli officiel (`git diff` contre `rudy-io/moli-os`)
- Hébergement : `hosted.rs`, `cli.rs`, crochets dans `main.rs`, `Cargo.toml` lib + bin ; une ligne clippy dans `catalogue.rs`.
- Test `a_valve_turned_by_hand_is_left_as_it_is_for_a_while` (`moli-heating`) : attend aussi la coupure de minuit (échouait de 22 h à minuit UTC). Proposition à l'officiel remise au propriétaire.
- Interface : retouches tablette de `Maison.svelte`, page `Voiture`, voitures sur la `Carte`.
- Pilotes enregistrés : `moli-netatmo`, `moli-hyundai`, `moli-offpeak` (heures creuses par horaires).
- Retrait propre (DECISIONS 12) : `DELETE /api/integrations/devices/{instance}` et `…/{instance}/{device}` (`moli-api`), `Hub::retire_instance`, `remembered_devices`, `forget_device` (`moli-runtime`), numéro rendu à la même prise (`managed_devices.rs`). Proposition à l'officiel remise au propriétaire (c'est lui qui poste).
- Tableau électrique : `[[energy.breaker]]` (`id`, `name`) dans `moli-energy` (`config.rs`, `lib.rs` : `breakers`), page `Energie.svelte` (disjoncteur = somme de ses appareils, jamais ajouté au total), clés `energie.disjoncteur*`, doc `historique-energie.md`.
- Côté Android : `android/` et `crates/moli-android`.

## Écran Android
- Refonte selon `android/REFONTE.md` : tous les lots livrés (accueil ; Pièces et affichage ; Chauffage ; Lumières ; Scènes et rythme ; Dehors et soleil ; Protection ; Assistants IA ; Assistant ; Accès et serveur ; Intégrations, Recherche réseau et Énergie sur le même cadre). **Rien de la refonte n'est encore essayé sur la tablette.**
- Mécanisme commun (`sections.rs`) : vérification par `moli_os::hosted::check` avant écriture, redémarrage, retour à l'ancien `moli.toml` s'il refuse. « Voir ce qui sera écrit » ; rien n'est écrit avant « Enregistrer ».
- Énergie : prix unique ou heures pleines / creuses (bloc `[[driver]] kind = "offpeak"`, sauf Linky lu), « Ce que Moli suit », chauffe-eau piloté. Commentaires écrits à la main dans `[energy]` non gardés. Le propriétaire a un Linky sans lecteur.
- Intégrations : catalogue officiel embarqué, blocs `[[driver]]` par `toml_edit`, secrets au coffre. Journal de Moli copiable (DECISIONS 8). Bandeau « Android peut mettre Moli en pause » tant que l'optimisation de batterie s'applique.

## Intégrations
- **Meross** : clé par le compte, tableau `devList` avec recherche d'adresse, renommage, ajout par l'API officielle, Retirer / Oublier.
- **Netatmo** (`crates/moli-netatmo`) : chauffage (pièce, maison, module), stations, Healthy Home Coach. Pièces lues toutes les 30 s, stations 10 min, maisons 30 min. Connexion par redirection `http://localhost:8791/netatmo`, à déclarer **exactement** dans l'application dev.netatmo.com (sinon `redirect_uri_mismatch`, mal affiché : correction proposée, non faite). Pas fait : programmes modifiables, caméras (PR officielle #331, conflit possible dans `integrations/netatmo/`), webhook.
- **Hyundai** (`crates/moli-hyundai`, modèle Home Assistant `hyundai_kia_connect_api`, Europe) : e-mail, mot de passe, PIN et session au coffre ; une voiture = un appareil ; ordres de HA (protocole CCS2 seulement si la voiture l'a ; la voiture du propriétaire est en ancien protocole) ; cache 30 min, réveil une fois par jour au plus hors 22 h – 7 h, pause 2 h sur « trop d'appels ». Page `#/voiture` : état, ordres avec ligne d'état (`last_order`), départs et heures creuses, historique complet, trajets d'un jour à la demande. Pas fait : carnet, départs « EV5 », destination GPS, images 360°, Kia, Genesis.
- **Enedis** : jeton accepté ; rien d'autre noté.

## Preuves (essayé sur la tablette)
Open-Meteo, clé et tableau Meross, recherche réseau, lancement direct, retrait et réimport, connexion Netatmo et pièces visibles, connexion Hyundai, page Voiture, déverrouillage, départs, trajets et consommation. Autres ordres Hyundai à essayer depuis la maison (Wi-Fi perdu près de la voiture). Moteur : 55 Mo dans l'APK.

## Non vérifié
- Netatmo : durée de vie du `refresh_token` inutilisé, limites d'appels, noms de champs sur un vrai compte, unités des stations, effet réel des modes.
- Meross : champs `devList` (d'après meross_iot) ; prise qui change d'adresse (table ARP illisible depuis Android 10 : réservation DHCP conseillée) ; « Oublier » jamais essayé.
- Recherche réseau : colonne MAC sans doute vide ; appareils muets absents.
- Optimisation de batterie désactivée par le propriétaire : effet sur la courbe Meross de nuit à confirmer.

## Veille officielle
`rudy-io/moli-os` : PR #331 (Netatmo caméras), #332 et branche `vehicules-torque` (OBD Torque Pro + carnet d'entretien, utile pour le carnet Ioniq), #224 (retrait sûr Matter). Rien sur Hyundai/Kia.

## Prochaine action
1. Le propriétaire essaie la refonte et les ordres Hyundai sur la tablette, puis corrections.
2. Automatismes : sur la page `Automatismes` (`Automatismes.svelte`, `auto/Editor.svelte`), au défilement un grand bloc bouge et laisse des écarts ; à reproduire sur la tablette puis corriger petitement.
3. Netatmo, en un lot quand il reprendra : consigne avec durée ou fin, absent / hors-gel jusqu'à une date, programme choisissable depuis le tableau de bord (le point `schedule` de l'appareil « maison » est à rendre visible). La durée du mode manuel revient sur l'ancienne décision « sans durée comme HA » : à confirmer.
