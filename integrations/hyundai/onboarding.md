# Onboarding : Hyundai Bluelink (Europe)

1. Avoir un compte **Bluelink Europe** (application « Bluelink » ou « myHyundai ») où la voiture est liée, avec son **PIN** à 4 chiffres. Si l'application vous a demandé d'accepter de nouvelles conditions, les accepter une fois : sinon Hyundai refuse les connexions venues d'ailleurs.
2. **Sur Android** : dans Intégrations, ouvrir « Hyundai Bluelink (Europe) », saisir l'e-mail, le mot de passe et le PIN du compte, choisir si Moli lit la **position GPS**, puis « Ajouter ». Les trois secrets vont au coffre ; Moli ne les redemande plus.
3. **Sur un ordinateur ou un Raspberry Pi** : ranger les trois secrets par un tube (jamais en clair) :
   - `read -rs V; printf %s "$V" | docker compose exec -T moli-os /moli-os secrets set hyundai username; unset V`
   - `read -rs V; printf %s "$V" | docker compose exec -T moli-os /moli-os secrets set hyundai password; unset V`
   - `read -rs V; printf %s "$V" | docker compose exec -T moli-os /moli-os secrets set hyundai pin; unset V`
   puis déclarer `[[driver]]` avec `id = "hyundai"` et `kind = "hyundai"` dans `data/moli.toml` (option `gps = true` pour la position) et redémarrer Moli.
4. Un mot de passe de plus de 20 caractères : certains comptes européens n'en gardent que les 20 premiers ; si Hyundai le refuse, essayer ces 20-là.
