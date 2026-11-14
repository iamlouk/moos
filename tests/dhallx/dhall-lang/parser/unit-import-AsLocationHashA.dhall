-- RUN: %dhall --parse %lang/tests/parser/success/unit/import/AsLocationHashA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{\./some/import sha256:0000000000000000000000000000000000000000000000000000000000000000 as Location}}
