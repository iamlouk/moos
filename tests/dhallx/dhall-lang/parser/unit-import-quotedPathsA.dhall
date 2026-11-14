-- RUN: %dhall --parse %lang/tests/parser/success/unit/import/quotedPathsA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{/foo/bar/baz qux}}
