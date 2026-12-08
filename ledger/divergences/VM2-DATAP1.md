## Observable by a package

| # | mechanism | GNU | romacs | why |
|---|---|---|---|---|
| VM2-DATAP1 | Data predicates and missing object producers | GNU `data.c:463,472` includes bool-vectors in arrays and sequences (`lisp.h:3322`). | The predicates in this lane classify every represented public object kind without numeric conversion; `arrayp`/`sequencep` classify real bool-vectors. `string-to-number` bignum results and radix and decimal bignum literals are accepted and classified. | Inherited representation gaps, not invented false answers or rounded integers. VM2-READ1 describes the missing objects. Syntax tables satisfy these GNU predicates, but their older `char-table-p`/`aref` consumer mismatch remains VM2-SY1. See `notes/data-predicates.md` for the finite domain and evidence IDs. | <!-- symbols: arrayp, sequencep, natnump, floatp, integer-or-marker-p, number-or-marker-p, char-or-string-p, markerp, vector-or-char-table-p -->
