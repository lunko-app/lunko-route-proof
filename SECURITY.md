# Security

## Reporting a vulnerability

Please write to [hello@lunko.app](mailto:hello@lunko.app), or use **Report a vulnerability** on the **Security** tab
of this repository. Do not open a public issue for something that is not fixed yet.

Tell us which program it is about (`lunko-check`, `lunko-nym` or `route-proof`), the version or the commit, and how to
see it happen.

## What counts as a vulnerability here

- anything that makes `lunko-check` or `lunko-nym` reach the network by another road than the Nym mixnet, apart from
  the Nym directory and the entry gateway, which the mixnet client itself talks to;
- anything sent before the person's yes, or sent differently from the text that was shown;
- a "YES" that the two operators' answers do not give;
- an answer of an operator that makes the part that reads it do more than read it;
- a leak that `route-proof` was built to see and does not.

## What these programs never have

No wallet, no private key, no signature, no account, no API key. They only read public data, so there is no secret of
yours in them to steal. A receipt you ask for holds your question and the answers in plain text: keep it as you would
keep a bank statement.
