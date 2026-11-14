-- RUN: %dhall --parse %lang/tests/parser/success/unit/import/importAltA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{env:UNSET1 as Text \? env:UNSET2 \? missing \? env:UNSET3 \? 2}}
