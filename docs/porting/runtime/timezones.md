# Time-zone Semantics

Correct time-zone behavior distinguishes historical rules from future Windows rule data. A current UTC offset cannot represent both.

| Input | Rule source | Purpose |
| --- | --- | --- |
| Historical timestamp | ICU historical transitions | Preserve past local-time behavior |
| Future timestamp | Windows future-oriented rule data | Apply the platform's future transitions |
| Zone identifier | Canonical zone mapping | Avoid display-name ambiguity |

<ArchifyDiagram name="porting-runtime-timezones" />

**Compatibility rule.** Converting a zone to its present offset discards transition semantics. Tests therefore include dates across transitions rather than only the present offset.

---

<small>See more: [Windows design baseline](https://github.com/fatfingererr/romacs-windows/blob/7335923d8dc3a059f3932af448654afa9accf460/README.md) `7335923d`</small>
