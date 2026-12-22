---
marp: true
theme: graphite
paginate: true
footer: Rooftop weather station
transition: fade
rature-font: geist
---

<!-- _class: title -->
<!-- _paginate: false -->

# A weather station on the roof

One year of readings, and what we changed

<!--
Welcome. Fifteen minutes, then the roof if it is dry.
-->

---

# Why build one

- The nearest official station is 14 km away
- The roof is *four degrees* warmer at night
- It cost less than a **bicycle**

---

<!-- _class: image-text -->

# The enclosure

Printed in two halves, vented from below.

1. Rain runs off the lid
2. Air comes in under the sensor

![bg right:42% contain](images/enclosure.svg)

<!--
Pass the spare one round.
-->

---

<!-- _class: two-columns -->

# Before and after the fan

## Before

- 3 °C too warm at noon
- Useless in full sun

<!-- rature: column -->

## After

- Within 0.4 °C all day
- Draws `20 mA`

---

# What it measures

| Sensor | Every | Accuracy |
|---|---|---|
| Temperature | 1 min | 0.3 °C |
| Humidity | 1 min | 2 % |
| Pressure | 5 min | 1 hPa |

---

# The dew point, in code

```rust
fn dew_point(celsius: f32, humidity: f32) -> f32 {
    let gamma = (humidity / 100.).ln() + 17.62 * celsius / (243.12 + celsius);
    243.12 * gamma / (17.62 - gamma)
}
```

<!--
The comment in the code explains the two constants.
-->

---

<!-- _transition: slide 0.8s -->

# The same, as a formula

$$
T_d = \frac{b \gamma}{a - \gamma}
$$

With $a = 17.62$ and $b = 243.12$.

---

# From the roof to the page

```mermaid
flowchart LR
  Sensor --> Radio --> Base --> Page
```

---

<!-- _backgroundColor: "#12324a" -->
<!-- _color: "#f2f6f9" -->

# The storm of March

The pressure fell **18 hPa** in six hours, and the station kept its readings.

> The mast moved. The sensor did not.

---

<!-- _class: image -->

![bg contain](images/enclosure.svg)

# Version two, on its bench

---

# What is next

- [ ] A rain gauge that does not clog
- [ ] A second station in the garden
- [x] A spare battery

See [the roadmap](roadmap.md).

---

<!-- _class: title -->
<!-- _paginate: false -->

# Thank you

Questions, then the roof

<!--
Bring the key of the roof.
-->
