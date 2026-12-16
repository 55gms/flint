# Media

Flint's logo and artwork. The mark is a chipped flint shard striking a spark.

| File | Use |
| --- | --- |
| `logo-mark.png` | The mark alone, 1024×1024, transparent |
| `logo-lockup-dark.png` | Mark and wordmark for dark backgrounds, transparent |
| `logo-lockup-light.png` | Mark and wordmark for light backgrounds, transparent |
| `banner.png` | Wide banner, 1536×512, with the tagline |
| `social-preview.png` | GitHub social preview, 1280×640 |
| `favicon-source.png` | The mark simplified for small sizes, 1024×1024, transparent |
| `favicon.ico`, `favicon-32.png` | Browser tab icon, made from `favicon-source.png` |
| `favicon-180.png` | Apple touch icon |

The README picks the light or dark lockup to match the reader's GitHub theme.

## Colours

| | Hex |
| --- | --- |
| Stone, dark | `#1c1b1f` |
| Stone | `#2a2830` |
| Stone, light | `#3a3742` |
| Spark, orange | `#ff7a18` |
| Spark, amber | `#ffb020` |
| Spark, yellow | `#ffe08a` |

## Making the small icons

```sh
cd media
ffmpeg -i favicon-source.png -vf scale=32:32:flags=lanczos favicon-32.png
ffmpeg -i favicon-source.png -vf scale=180:180:flags=lanczos favicon-180.png
ffmpeg -i favicon-source.png -vf scale=48:48:flags=lanczos favicon.ico
```

The artwork was generated with an image model (OpenAI's, through the Codex CLI) and picked by hand.
