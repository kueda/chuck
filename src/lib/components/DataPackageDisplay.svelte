<script lang="ts">
import type { DataPackageData } from '$lib/utils/dataPackage';

interface Props {
  data: DataPackageData;
}

const { data }: Props = $props();
</script>

<div class="space-y-6">
  {#if data.title || data.profile}
    <section class="space-y-1">
      {#if data.title}
        <p class="text-surface-700-300">
          <span class="font-medium">Title:</span> {data.title}
        </p>
      {/if}
      {#if data.profile}
        <p class="text-surface-700-300">
          <span class="font-medium">Profile:</span> {data.profile}
        </p>
      {/if}
    </section>
  {/if}

  {#each data.tables as table}
    <section>
      <h2 class="text-lg font-semibold mb-2">{table.name}</h2>
      <p class="text-surface-700-300">
        <span class="font-medium">Location:</span> {table.paths.join(', ')}
      </p>
      {#if table.fields.length > 0}
        <details class="mt-3" open={table.name === 'occurrence'}>
          <summary class="font-medium mb-1 cursor-pointer">
            Fields ({table.fields.length})
          </summary>
          <table class="table">
            <thead>
              <tr>
                <th>Name</th>
                <th>Key</th>
                <th>Description</th>
              </tr>
            </thead>
            <tbody>
              {#each table.fields as field}
                <tr>
                  <td>
                    {#if field.term?.match(/^http/)}
                      <a href={field.term} target="_blank"><code>{field.name}</code></a>
                    {:else}
                      <code>{field.name}</code>
                    {/if}
                  </td>
                  <td>{field.key}</td>
                  <td class="whitespace-normal">{field.description}</td>
                </tr>
              {/each}
            </tbody>
          </table>
        </details>
      {/if}
    </section>
  {/each}
</div>
