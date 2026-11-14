-- RUN: %dhall --parse %lang/tests/parser/success/unit/import/urls/escapedQueryA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{https://example\.com/foo\?a%20b=c%2fd&e\+f/\?}}
