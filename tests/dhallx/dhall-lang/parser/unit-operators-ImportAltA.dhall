-- RUN: %dhall --parse %lang/tests/parser/success/unit/operators/ImportAltA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{x \? y}}
