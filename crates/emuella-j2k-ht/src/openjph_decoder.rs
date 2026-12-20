// SPDX-License-Identifier: BSD-2-Clause
//
// This module isolates the 32-bit HT cleanup bitplane bound aligned with the
// OpenJPH block decoders at the pinned revision below.
//
// Source: https://github.com/aous72/OpenJPH
// Commit: 2d0a033a135fb58dab87ea9551db8870e5b68548
// Files: src/core/coding/ojph_block_decoder32.cpp and
//        src/core/coding/ojph_block_decoder64.cpp
// Copyright (c) 2019, Aous Naman
// Copyright (c) 2019, Kakadu Software Pty Ltd, Australia
// Copyright (c) 2019, The University of New South Wales, Australia
// All rights reserved.
//
// Modified for Emuella: translated to safe Rust with checked arithmetic and
// structured errors; the coefficient reconstruction was removed under approved
// maintainer decision 34. See THIRD_PARTY.md
// and LICENSE-BSD-2-CLAUSE in the packaged crate.

use super::HtLayoutError;

pub(super) fn cleanup_bitplane_from_missing_msbs(
    missing_most_significant_bitplanes: u8,
) -> Result<u8, HtLayoutError> {
    if missing_most_significant_bitplanes >= 30 {
        return Err(HtLayoutError::InvalidCleanupBitplane {
            missing_most_significant_bitplanes,
        });
    }
    Ok(30 - missing_most_significant_bitplanes)
}
