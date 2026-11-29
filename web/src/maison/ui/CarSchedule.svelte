<script>
  import { value, nameOf, act, pending } from '../lib/home.svelte.js';
  import { t } from '../../lib/i18n.svelte.js';
  import { parsed, editable, planProblem, planText, WEEK } from '../lib/car.js';
  import Icon from './Icon.svelte';

  /** The car's two departures (charged and, if asked, warmed for that
   *  time) and its off-peak charging: one form, sent whole with one touch
   *  (Hyundai takes the plan whole). Nothing is sent before « Enregistrer ». */
  /** `busy`: an order of the car is on its way (Hyundai takes one at a time). */
  let { id, busy = false } = $props();

  const current = $derived(editable(parsed(value(id, 'schedule'))));
  const known = $derived(value(id, 'schedule') != null);
  let draft = $state(null);
  const plan = $derived(draft ?? current);
  const changed = $derived(draft != null && planText(draft) !== planText(current));
  const problem = $derived(draft ? planProblem(draft) : null);
  const sending = $derived(pending(id, 'schedule'));

  function edit(change) {
    const next = structuredClone($state.snapshot(plan));
    change(next);
    draft = next;
  }
  function toggleDay(i, day) {
    edit((p) => {
      const days = p.departures[i].days;
      p.departures[i].days = days.includes(day) ? days.filter((x) => x !== day) : [...days, day];
    });
  }
  async function save() {
    if (!draft || problem) return;
    const outcome = await act(`${id}/schedule`, planText(draft), t('salon.voiture.depart.act', { nom: nameOf(id) }));
    if (outcome === 'ok') draft = null;
  }
  const dayName = (day) => t(`salon.voiture.jour.${day}`);
</script>

<details class="block">
  <summary><Icon name="clock" size={16} />{t('salon.voiture.depart.titre')}</summary>
  {#if !known}<p class="muted note">{t('salon.voiture.depart.inconnu')}</p>{/if}
  <div class="plan">
    {#each plan.departures as dep, i (i)}
      <fieldset>
        <legend>
          <label><input type="checkbox" checked={dep.enabled} onchange={(e) => edit((p) => (p.departures[i].enabled = e.currentTarget.checked))} />{t('salon.voiture.depart.numero', { n: i + 1 })}</label>
        </legend>
        <div class="line">
          <label>{t('salon.voiture.depart.heure')} <input type="time" value={dep.time} onchange={(e) => edit((p) => (p.departures[i].time = e.currentTarget.value))} /></label>
        </div>
        <div class="days" role="group" aria-label={t('salon.voiture.depart.jours')}>
          {#each WEEK as day (day)}
            <button type="button" class:on={dep.days.includes(day)} aria-pressed={dep.days.includes(day)} onclick={() => toggleDay(i, day)}>{dayName(day)}</button>
          {/each}
        </div>
        <div class="line">
          <label><input type="checkbox" checked={dep.climate} onchange={(e) => edit((p) => (p.departures[i].climate = e.currentTarget.checked))} />{t('salon.voiture.depart.clim')}</label>
          {#if dep.climate}
            <label>{t('salon.voiture.temperature')}
              <select value={dep.temperature} onchange={(e) => edit((p) => (p.departures[i].temperature = Number(e.currentTarget.value)))}>
                {#each Array.from({ length: 21 }, (_, k) => 17 + k / 2) as temp (temp)}<option value={temp}>{temp} °C</option>{/each}
              </select>
            </label>
            <label><input type="checkbox" checked={dep.defrost} onchange={(e) => edit((p) => (p.departures[i].defrost = e.currentTarget.checked))} />{t('salon.voiture.degivrage')}</label>
          {/if}
        </div>
      </fieldset>
    {/each}

    <fieldset>
      <legend>{t('salon.voiture.depart.heures_creuses')}</legend>
      <div class="line">
        <label><input type="checkbox" checked={plan.charging} onchange={(e) => edit((p) => (p.charging = e.currentTarget.checked))} />{t('salon.voiture.depart.charge_programmee')}</label>
      </div>
      <div class="line">
        <label>{t('salon.voiture.depart.de')} <input type="time" value={plan.offpeak_start} onchange={(e) => edit((p) => (p.offpeak_start = e.currentTarget.value))} /></label>
        <label>{t('salon.voiture.depart.a')} <input type="time" value={plan.offpeak_end} onchange={(e) => edit((p) => (p.offpeak_end = e.currentTarget.value))} /></label>
      </div>
      <div class="line">
        <label><input type="radio" name="offpeak-{id}" checked={!plan.offpeak_only} onchange={() => edit((p) => (p.offpeak_only = false))} />{t('salon.voiture.depart.creuses_dabord')}</label>
        <label><input type="radio" name="offpeak-{id}" checked={plan.offpeak_only} onchange={() => edit((p) => (p.offpeak_only = true))} />{t('salon.voiture.depart.creuses_seulement')}</label>
      </div>
    </fieldset>

    {#if problem}<p class="warn">{t(problem)}</p>{/if}
    <div class="actions">
      <button class="act primary" disabled={!changed || !!problem || sending || busy} onclick={save}><Icon name="save" size={18} />{t('salon.voiture.depart.enregistrer')}</button>
      {#if draft}<button class="act" onclick={() => (draft = null)}>{t('commun.annuler')}</button>{/if}
    </div>
    <p class="muted note">{t('salon.voiture.depart.aide')}</p>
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
  }

  .plan {
    display: grid;
    gap: 12px;
    margin-top: 12px;
  }

  fieldset {
    border: 1px solid var(--surface-3);
    border-radius: var(--r-sm);
    padding: 10px 12px;
    display: grid;
    gap: 8px;
    margin: 0;
  }

  legend {
    font-weight: 650;
    padding: 0 4px;
  }

  label {
    display: inline-flex;
    align-items: center;
    gap: 6px;
    font-size: 14px;
  }

  .line {
    display: flex;
    flex-wrap: wrap;
    gap: 8px 18px;
    align-items: center;
  }

  input[type='time'],
  select {
    font: inherit;
    padding: 4px 6px;
    border-radius: var(--r-sm);
    border: 1px solid var(--surface-3);
    background: var(--surface);
    color: var(--ink);
  }

  .days {
    display: flex;
    flex-wrap: wrap;
    gap: 6px;
  }

  .days button {
    min-width: 44px;
    padding: 6px 10px;
    border-radius: 999px;
    border: 0;
    background: var(--surface);
    color: var(--ink-2);
    font: inherit;
    font-size: 13px;
    cursor: pointer;
  }

  .days button.on {
    background: var(--cool);
    color: #fff;
  }

  .actions {
    display: flex;
    gap: 10px;
  }

  .act {
    display: inline-flex;
    align-items: center;
    gap: 8px;
    border: 0;
    border-radius: 999px;
    padding: 10px 18px;
    font: inherit;
    font-weight: 650;
    background: var(--surface);
    color: var(--ink);
    cursor: pointer;
  }

  .act.primary {
    background: var(--cool);
    color: #fff;
  }

  .act:disabled {
    opacity: 0.5;
    cursor: default;
  }

  .note {
    margin: 0;
    font-size: 12px;
  }

  .warn {
    margin: 0;
    color: var(--alert);
    font-size: 14px;
  }
</style>
