-- RUN: %dhall --parse %lang/tests/parser/success/quotedUnionLabelA.dhall | FileCheck %s

-- CHECK: {{<foo : Natural \|  : Natural \|   : Natural>}}
