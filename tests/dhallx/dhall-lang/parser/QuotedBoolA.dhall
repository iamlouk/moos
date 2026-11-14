-- RUN: %dhall --parse %lang/tests/parser/success/unit/QuotedBoolA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{Bool}}
