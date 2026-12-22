# Night train to Kyoto

**Field notes · 18 October** &nbsp; / &nbsp; *A Markdown reading sample*

At 21:40 the platform clock blinked. Somewhere behind us, a bicycle bell rang twice.
We had **two tickets**, *one folding map* and ~~a plan~~ **a very *loose* timetable**.

Select just **folding map** in this sentence, right-click it, and choose Copy. Try the same with part of a code comment, then across two lines in a table.

[Timetable](#timetable) · [Field kit](#field-kit) · [Code](#code) · [Diagrams](#diagrams) · [Media](#media) · [Edge cases](#edge-cases)

## Timetable

| Stop | Platform | What to look for | Distance |
| :--- | :---: | :--- | ---: |
| Tokyo | 14 | Pick up the **blue** envelope | 0 km |
| Shin-Yokohama | 3 | Ask for `A\|B` at the counter | 26 km |
| Nagoya | 16 | Leave enough time to find the south exit and the small bakery under the stairs | 366 km |
| Kyoto | — | [Station guide][guide] | 514 km |

### Wide table

| Route | Mon | Tue | Wed | Thu | Fri | Sat | Sun | Reference |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | --- |
| Local | 8 | 8 | 8 | 8 | 10 | 12 | 12 | `local_weekend_extra_2026_10_18_kyoto_south` |
| Express | 4 | 4 | | 4 | 6 | 6 | 6 | 週末の追加便 |

## Field kit

- [x] Pack the camera
  - [x] Charge both batteries
  - [ ] Find the spare card
- [ ] Print the tickets

3. Check the departure board.
4. Choose a seat.
   - Window for the view
   - Aisle for the legroom
5. Write down the platform number.[^platform]

> We were already moving before I heard the whistle.
>
> > Or perhaps it was the kettle in the buffet car.

---

> [!NOTE]
> All times in this example are fictional.

> [!TIP]
> Try a narrow pane and a large font.

> [!IMPORTANT]
> Keep the ticket until the final gate.

> [!WARNING]
> The last train leaves soon.

> [!CAUTION]
> Mind the gap.

## Code

Select part of a line and right-click. Compare **Copy** with **Copy code**, then move the pointer away to hide the toolbar.

### Rust

```rust
// Keep a seat by the window.
fn fare(stops: u32) -> String {
    let yen = 180 + stops * 45;
    format!("¥{yen}")
}
```

### Bash

```bash
#!/usr/bin/env bash
stops=(Tokyo Nagoya Kyoto)
for stop in "${stops[@]}"; do
    printf 'Next stop: %s\n' "$stop"
done
```

### POSIX sh

```sh
#!/bin/sh
destination=${1:-Kyoto}
if [ -n "$destination" ]; then
    printf '%s\n' "$destination"
fi
```

### PowerShell

```powershell
# Number the stops in order.
$stops = @('Tokyo', 'Nagoya', 'Kyoto')
$stops | ForEach-Object { Write-Output "Next stop: $_" }
```

### Python

```python
def stops_after(stops: list[str], current: str) -> list[str]:
    return stops[stops.index(current) + 1:]
```

### TypeScript

```typescript
type Ticket = { seat: string; valid: boolean };
const seats = (tickets: Ticket[]) => tickets.filter(t => t.valid).map(t => t.seat);
```

### JSON and YAML

```json
{"train": 7, "seats": ["4A", "4B"], "delayed": false}
```

```yaml
route:
  - Tokyo
  - Kyoto
reserved: true
```

### Patch and plain text

```diff
- Platform 12
+ Platform 14
```

    A four-space indented block
        preserves indentation.

~~~~markdown
```text
A fence inside a fence.
```
~~~~

## Diagrams

Hover over each diagram, switch to source, then move away.

```mermaid
flowchart LR
    A[Station] --> B{Ticket ready?}
    B -->|Yes| C[Gate]
    B -->|No| D[Ticket office]
    D --> C
    C --> E[Platform]
```

```mermaid
sequenceDiagram
    participant Rider
    participant Gate
    Rider->>Gate: Scan ticket
    alt Valid
        Gate-->>Rider: Open gate
    else Expired
        Gate-->>Rider: See attendant
    end
```

## Media

These examples use files already in the repository.

![Reviewable window](./readme-hero.png "Reviewable")

[![Amendable](../assets/amendable.png)](https://amendable.io)

<img src="../assets/amendable.png" width="140" alt="Half-width logo">

### Animated demo

![Reviewable walkthrough](reviewable-demo.gif)

## Edge cases

These are comparison samples. Some readers leave extensions as literal text.

### Color and emphasis

**Strong** · *italic* · ***both*** · ~~removed~~ · `inline code` · ==highlight== · <mark>marked text</mark>

Color literals for comparison with GitHub comments — `#0969DA`, `rgb(46, 160, 67)`, `hsl(35, 95%, 50%)`.

#### Links and line breaks

<https://github.com/LaunchPlatform/reviewable> · https://github.com/LaunchPlatform/reviewable · [reference link][guide] · [relative link](../README.md)

This line ends with a backslash.\
Here is the next line.<br>And one after an HTML break.

##### Escapes and scripts

\*literal stars\* · \[brackets\] · ``a single ` inside`` · A &amp; B · H<sub>2</sub>O · x<sup>2</sup> · <kbd>Ctrl</kbd> + <kbd>C</kbd>

京都駅から出発します。 Café · naïve · é · مرحباً بالعالم · שלום · 🚉 🌙

###### Math and disclosure

Inline math $d = vt$ and a display equation

$$
\sum_{i=1}^{n} d_i = D
$$

<details>
<summary>Open the conductor’s notebook</summary>

- Two passengers
- One bicycle

</details>

End of the line.[^platform]

[guide]: https://www.japan.travel/en/ "Japan travel guide"
[^platform]: Platform numbers change. Check the board before boarding.
