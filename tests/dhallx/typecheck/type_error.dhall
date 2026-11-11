-- RUN: %not %dhall %s 2>&1 | FileCheck %s --check-prefix=ERR

{ a = 1 + True }
-- ERR: Type error
-- ERR-SAME: expected Natural, found Bool
