// Diagnostic binary only. Observe this process and emit aggregate byte counts.
#include <inttypes.h>
#include <mach/mach.h>
#include <mach/mach_vm.h>
#include <malloc/malloc.h>
#include <stdio.h>
#include <unistd.h>

struct totals {
    uint64_t count, mapped, resident, dirty, swapped, reusable;
};

// Skip shared submaps. Bucket top-level leaf regions by VM tag. No addresses
// leave the process. Keep large allocations separate from other malloc tags.
static void sample_regions(int fd) {
    struct totals tags[257] = {0};
    const uint64_t page = (uint64_t)getpagesize();
    mach_vm_address_t address = 0;
    kern_return_t status;
    unsigned skipped = 0;
    for (;;) {
        mach_vm_size_t size = 0;
        natural_t depth = 0;
        vm_region_submap_info_data_64_t info = {0};
        mach_msg_type_number_t count = VM_REGION_SUBMAP_INFO_COUNT_64;
        status = mach_vm_region_recurse(mach_task_self(), &address, &size, &depth,
                                        (vm_region_recurse_info_t)&info, &count);
        if (status != KERN_SUCCESS) break;
        if (size == 0 || address + size <= address) {
            status = KERN_FAILURE;
            break;
        }
        address += size;
        if (info.is_submap) {
            skipped++;
            continue;
        }
        struct totals *t = &tags[info.user_tag < 256 ? info.user_tag : 256];
        t->count++;
        t->mapped += size;
        t->resident += page * info.pages_resident;
        t->dirty += page * info.pages_dirtied;
        t->swapped += page * info.pages_swapped_out;
        t->reusable += page * info.pages_reusable;
    }
    dprintf(fd, "\"complete\":%d,\"submaps\":%u,\"tags\":{",
            status == KERN_INVALID_ADDRESS, skipped);
    const char *separator = "";
    for (unsigned i = 0; i < 257; i++) {
        const struct totals *t = &tags[i];
        if (!t->count) continue;
        dprintf(fd, "%s\"%u\":[%" PRIu64 ",%" PRIu64 ",%" PRIu64 ",%" PRIu64
                    ",%" PRIu64 ",%" PRIu64 "]", separator, i, t->count, t->mapped,
                t->resident, t->dirty, t->swapped, t->reusable);
        separator = ",";
    }
    dprintf(fd, "}}\n");
}

void perf8a_sample(int fd, uint64_t live, uint8_t request) {
    // R is a separate intervention after all ordinary and idle measurements.
    size_t relief = request == 'R' ? malloc_zone_pressure_relief(NULL, 0) : 0;
    malloc_statistics_t heap = {0};
    malloc_zone_statistics(NULL, &heap);
    task_vm_info_data_t task = {0};
    mach_msg_type_number_t count = TASK_VM_INFO_COUNT;
    kern_return_t rc = task_info(mach_task_self(), TASK_VM_INFO, (task_info_t)&task, &count);
    dprintf(fd, "{\"request\":%u,\"live\":%" PRIu64 ",\"in_use\":%zu,\"reserved\":%zu,"
                "\"blocks\":%u,\"relief\":%zu,\"task_status\":%d,\"physical\":%" PRIu64
                ",\"compressed\":%" PRIu64 ",\"reusable\":%" PRIu64 ",",
            (unsigned)request, live, heap.size_in_use, heap.size_allocated,
            heap.blocks_in_use, relief, rc, (uint64_t)task.phys_footprint,
            (uint64_t)task.compressed, (uint64_t)task.reusable);
    sample_regions(fd);
}
