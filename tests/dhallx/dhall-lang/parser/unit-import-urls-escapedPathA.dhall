-- RUN: %dhall --parse %lang/tests/parser/success/unit/import/urls/escapedPathA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{https://example\.com/a%20b/c%2fd/e\+f/g%2dh}}
