-- RUN: %dhall --parse %lang/tests/parser/success/unit/QuotedTypeA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{Type}}
