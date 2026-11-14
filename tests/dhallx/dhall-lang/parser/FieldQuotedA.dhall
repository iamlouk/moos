-- RUN: %dhall --parse %lang/tests/parser/success/unit/FieldQuotedA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{r\.x}}
