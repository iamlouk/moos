-- RUN: %dhall --parse %lang/tests/parser/success/quotedUnionLabelA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{<foo : Natural \|  : Natural \|   : Natural>}}
