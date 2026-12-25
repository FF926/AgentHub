#import <QuartzCore/QuartzCore.h>
#import "Hub.h"

// Pure Black OLED + Pure Flat Zero-Shadow mode disables system frosted glass blur.
// Keep symbol exported so ObjC/Swift bridging in Hub.h links cleanly.
double hub_material_radius(CALayer *layer, double radius) {
    (void)layer;
    (void)radius;
    return -1;
}
