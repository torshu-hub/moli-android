<script>
  import { value, since, num, relative, home } from '../lib/home.svelte.js';
  import { t, locale } from '../../lib/i18n.svelte.js';
  import { parsed, per100 } from '../lib/car.js';
  import Icon from './Icon.svelte';

  /** What the car's history gives, read only (Hyundai's figures, read every
   *  6 hours): consumption, this month's and today's trips, the last days.
   *  A first look at the data; the car's logbook will be its own page. */
  let { id } = $props();

  const v = (k) => value(id, k);
  const days = $derived(parsed(v('driving_days'), []).slice().reverse());
  const month = $derived(parsed(v('trips_month')));
  const today = $derived(parsed(v('trips_today'), []));
  const read = $derived(since(id, 'trips_month') ?? since(id, 'driving_days') ?? since(id, 'consumption_30d'));
  const date = (iso) => new Date(`${iso}T12:00:00`).toLocaleDateString(locale(), { weekday: 'short', day: 'numeric', month: 'short' });
  const minutes = (m) => (typeof m === 'number' ? `${Math.floor(m / 60)} h ${String(Math.round(m % 60)).padStart(2, '0')}` : '—');
</script>

<details class="block">
  <summary><Icon name="history" size={16} />{t('salon.voiture.trajets.titre')}{#if read}<span class="muted"> · {t('salon.voiture.trajets.lu', { quand: relative(read, home.now) })}</span>{/if}</summary>
  <div class="content">
    <div class="facts">
      {#if typeof v('consumption_30d') === 'number'}<span><small>{t('salon.voiture.trajets.conso_30j')}</small><b class="num">{num(v('consumption_30d'), 1)} kWh/100 km</b></span>{/if}
      {#if typeof v('energy_used_total') === 'number'}<span><small>{t('salon.voiture.trajets.energie_totale')}</small><b class="num">{num(v('energy_used_total'))} kWh</b></span>{/if}
      {#if typeof v('energy_regenerated_total') === 'number'}<span><small>{t('salon.voiture.trajets.recuperee')}</small><b class="num">{num(v('energy_regenerated_total'))} kWh</b></span>{/if}
    </div>

    {#if month}
      <h3>{t('salon.voiture.trajets.mois')}</h3>
      <div class="facts">
        <span><small>{t('salon.voiture.trajets.distance')}</small><b class="num">{num(month.km)} km</b></span>
        <span><small>{t('salon.voiture.trajets.conduite')}</small><b class="num">{minutes(month.drive_min)}</b></span>
        <span><small>{t('salon.voiture.trajets.moyenne')}</small><b class="num">{num(month.avg_kmh)} km/h</b></span>
        <span><small>{t('salon.voiture.trajets.maxi')}</small><b class="num">{num(month.max_kmh)} km/h</b></span>
        <span><small>{t('salon.voiture.trajets.jours_roules')}</small><b class="num">{num(month.days?.length ?? 0)}</b></span>
      </div>
    {/if}

    <h3>{t('salon.voiture.trajets.aujourdhui')}</h3>
    {#if today.length}
      <table>
        <thead><tr><th>{t('salon.voiture.trajets.depart')}</th><th>{t('salon.voiture.trajets.distance')}</th><th>{t('salon.voiture.trajets.duree')}</th><th>{t('salon.voiture.trajets.moyenne')}</th><th>{t('salon.voiture.trajets.maxi')}</th></tr></thead>
        <tbody>
          {#each today as trip, i (i)}
            <tr><td>{trip.time}</td><td class="num">{num(trip.km, 1)} km</td><td class="num">{num(trip.drive_min)} min</td><td class="num">{num(trip.avg_kmh)} km/h</td><td class="num">{num(trip.max_kmh)} km/h</td></tr>
          {/each}
        </tbody>
      </table>
    {:else}
      <p class="muted">{t('salon.voiture.trajets.aucun_trajet')}</p>
    {/if}

    {#if days.length}
      <h3>{t('salon.voiture.trajets.jours')}</h3>
      <table>
        <thead><tr><th>{t('salon.voiture.trajets.jour')}</th><th>{t('salon.voiture.trajets.distance')}</th><th>{t('salon.voiture.trajets.energie')}</th><th>kWh/100 km</th><th>{t('salon.voiture.trajets.clim')}</th></tr></thead>
        <tbody>
          {#each days as row (row.date)}
            <tr><td>{date(row.date)}</td><td class="num">{num(row.km)} km</td><td class="num">{num(row.kwh, 1)} kWh</td><td class="num">{num(per100(row), 1)}</td><td class="num">{num(row.climate_kwh, 1)} kWh</td></tr>
          {/each}
        </tbody>
      </table>
    {/if}
    <p class="muted note">{t('salon.voiture.trajets.aide')}</p>
  </div>
</details>

<style>
  .block {
    border-radius: var(--r-md);
    background: var(--surface-2);
    padding: 10px 14px;
  }

  .block summary {
    cursor: pointer;
    display: flex;
    align-items: center;
    gap: 8px;
    font-weight: 650;
    flex-wrap: wrap;
  }

  .block summary .muted {
    font-weight: 500;
    font-size: 13px;
  }

  .content {
    display: grid;
    gap: 10px;
    margin-top: 12px;
    overflow-x: auto;
  }

  h3 {
    margin: 6px 0 0;
    font-size: 14px;
    font-weight: 650;
    color: var(--ink-2);
  }

  .facts {
    display: flex;
    flex-wrap: wrap;
    gap: 8px 24px;
  }

  .facts span {
    display: grid;
    gap: 2px;
  }

  .facts small {
    color: var(--ink-3);
    font-size: 12px;
    font-weight: 600;
  }

  .facts b {
    font-size: 16px;
    font-weight: 650;
  }

  table {
    border-collapse: collapse;
    font-size: 13px;
    width: 100%;
  }

  th,
  td {
    text-align: left;
    padding: 4px 8px;
    border-bottom: 1px solid var(--surface-3);
    white-space: nowrap;
  }

  th {
    color: var(--ink-3);
    font-weight: 600;
  }

  .note {
    margin: 0;
    font-size: 12px;
  }
</style>
