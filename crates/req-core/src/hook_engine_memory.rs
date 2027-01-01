//! The memory of the script engine, with the limit of the hook. The engine has a limit of its own, but when it is
//! passed it reports anything from an error to a bare `null` to nothing at all; here the run learns of it for sure.

use crate::hook_engine_types::HookError;
use crate::hook_run_state::HookRun;
use rquickjs::allocator::{Allocator, RustAllocator};
use std::sync::Arc;

pub(crate) struct LimitedMemory {
    run: Arc<HookRun>,
    used: usize,
}

impl LimitedMemory {
    pub fn new(run: Arc<HookRun>) -> Self {
        Self { run, used: 0 }
    }

    /// Ends the hook when `more` bytes do not fit. Also keeps absurd sizes away from `RustAllocator`, which
    /// panics on them.
    fn fits(&self, more: usize) -> bool {
        let fits = self.used.checked_add(more).is_some_and(|total| total <= self.run.limits.memory);
        if !fits {
            self.run.stop(HookError::OutOfMemory);
        }
        fits
    }

    fn count(&mut self, block: *mut u8) -> *mut u8 {
        if !block.is_null() {
            // SAFETY: `block` was just made by `RustAllocator`.
            self.used += unsafe { RustAllocator::usable_size(block) };
        }
        block
    }
}

// SAFETY: every block comes from `RustAllocator` and goes back to it unchanged; this type only counts and refuses.
unsafe impl Allocator for LimitedMemory {
    fn alloc(&mut self, size: usize) -> *mut u8 {
        if !self.fits(size) {
            return std::ptr::null_mut();
        }
        self.count(RustAllocator.alloc(size))
    }

    fn calloc(&mut self, count: usize, size: usize) -> *mut u8 {
        if !self.fits(count.saturating_mul(size)) {
            return std::ptr::null_mut();
        }
        self.count(RustAllocator.calloc(count, size))
    }

    unsafe fn dealloc(&mut self, block: *mut u8) {
        // SAFETY: the caller passes a block of this allocator.
        unsafe {
            self.used -= RustAllocator::usable_size(block);
            RustAllocator.dealloc(block);
        }
    }

    unsafe fn realloc(&mut self, block: *mut u8, new_size: usize) -> *mut u8 {
        if block.is_null() {
            return self.alloc(new_size);
        }
        // SAFETY: the caller passes a block of this allocator; it stays valid when null is returned.
        unsafe {
            let old_size = RustAllocator::usable_size(block);
            if !self.fits(new_size.saturating_sub(old_size)) {
                return std::ptr::null_mut();
            }
            let moved = RustAllocator.realloc(block, new_size);
            if !moved.is_null() {
                self.used -= old_size;
            }
            self.count(moved)
        }
    }

    unsafe fn usable_size(block: *mut u8) -> usize {
        // SAFETY: the caller passes a block of this allocator.
        unsafe { RustAllocator::usable_size(block) }
    }
}
