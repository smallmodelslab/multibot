# Squircle avatars

The bot's face is the approved closed squircle in its color, with its saved hat
and glasses, chosen under Bot in Settings, or when a team bot is made. A team
bot, and one from before it had an outfit, gets a stable one from its ID.

`appearance.ts` defines identity and validated accessory choices. `motion.ts`
samples deterministic six-second loops. `parts.ts` holds the face, outfits and
colours, which the landing page (`site/`) draws from too; `artwork.ts` renders
a pose as SVG from them, for the phone and the relay's pages. The desktop app
draws the same face in `app/src/avatar.rs`.
`gif.ts` uses the same poses and SVG renderer, with a single global palette and
transparent disposal. GIF delays are rounded cumulatively to GIF's
centiseconds, preserving the total six-second duration even at 30fps.

Generate a GIF:

```sh
bun run avatar:gif --hue 215 --hat cap --glasses round --out blue-bot.gif
bun run avatar:gif --hue 330 --hat party --motion asking --size 512 --fps 30 --out pink-bot.gif
```

Hats: `none`, `beanie`, `cap`, `top-hat`, `party`.
Glasses: `none`, `round`, `square`, `sunglasses`.
Motions: `look-around`, `working`, `asking`.
Default exports are transparent 256×256 GIFs at 20fps, looping forever.
