# Distribution and backlog · 2026-12-27

Use the signed-off GitHub release source at v0.34.0 (aa3096d). Keep the
development version separate. Verify package contents, dry-run all five
crates and publish dependencies first. Check the registry after each step.
Do not republish a version or advance the binary manifests.

Check the existing winget submission against the upstream repository.
A submitted manifest is not an accepted package. Keep the original backlog
entries with their resolutions, pending evidence or explicit limitations.
Verify version consistency and packaging tests before closing this checkpoint.

## Verified 2026-12-28

All five downloaded archives matched the local packages byte for byte. Each archive records commit aa3096d9aff24cc003a59ceeaee1cd599557df84. The registry listed all five as active with these SHA-256 checksums.

```text
tinytop 0.34.0 5c96c8cf2829aa250e4548b59a57186f7b24db30ad20bbdf400999fe58d1da67
tinytop-collectors 0.34.0 f59b0b9ffd939bb7be898f3016e54c9ada04c32c86c6c5f375d09101ab6119e8
tinytop-link 0.1.0 f3e6720f1f60cd18a7ed9b6b6973f9bc58f69519a198db5ebbbf49f163b274d2
tinytop-store 0.34.0 da42434e798e4f24d49d2bf488ae016319c392e1744b85153882cca4ab088f2f
tinytop-types 0.34.0 4322bf5998c4fb1ada87d1c2c629d6b8588cc2c6319c772ea970d7f1c5b5cd8e
```
