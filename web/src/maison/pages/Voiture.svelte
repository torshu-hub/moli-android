<script>
  import { hub } from '../lib/home.svelte.js';
  import { t } from '../../lib/i18n.svelte.js';
  import { carsOf } from '../lib/car.js';
  import CarCard from '../ui/CarCard.svelte';

  /** The house's cars (a connected car's driver: Hyundai Bluelink). */
  const cars = $derived(carsOf(hub.devices, hub.drivers));
</script>

<div class="voiture">
  <header>
    <h1 class="page-title">{t('salon.voiture.titre')}</h1>
    <p class="page-sub">{t('salon.voiture.sous_titre')}</p>
  </header>

  {#if cars.length}
    <div class="grid">
      {#each cars as car (car.id)}
        <CarCard id={car.id} />
      {/each}
    </div>
  {:else}
    <p class="muted">{t('salon.voiture.aucune')}</p>
  {/if}
</div>

<style>
  .voiture {
    display: grid;
    grid-template-columns: minmax(0, 1fr);
    gap: 20px;
  }

  .grid {
    display: grid;
    grid-template-columns: repeat(auto-fit, minmax(min(100%, 520px), 1fr));
    gap: 20px;
    align-items: start;
  }
</style>
